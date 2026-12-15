# Rust tab handling in Yab Phantom

The Phantom builder compiles [phantom-tabs](../Rust/PhantomTabs/src/lib.rs)
as a static library. It uses the Rust standard library and no external crates.
Only the Phantom build and its test command enable `PHANTOM_RUST`. The
ordinary Yab targets continue to use Swift. Both browsers keep their
existing page engines.

[The window core](phantom-core.md) and [scheduler](phantom-scheduling.md)
extend the original core. The comparisons below document the earlier
prototype, including the preview misses that prompted this work.

## Original tab policies

| Path | Decision |
| --- | --- |
| Tab lookup | A sorted index maps UUIDs to row positions. Swift invalidates it on every row change. Rows with fewer than 32 tabs and the first three reads of any row use a direct scan. |
| Ctrl+Tab | The active tab leads, followed by recently touched tabs. Hidden agent tabs and sleeping pins and kept tabs are excluded. One half of each split survives. Equal timestamps preserve row order. |
| Share picker | Without split pairs, partial selection finds the first five eligible tabs before sorting just those five. |
| Next and previous | Keyboard navigation wraps at each end and passes hidden and sealed rows. |
| Closing | The most recently touched eligible tab wins when the browser calls for a return to the previous page. A live-only return excludes every sleeping tab. |
| Idle timer | The awake clock, wait interval, frequent visits and recently used tabs determine which tabs advance to live checks, oldest first. |
| Critical memory pressure | Among eligible tabs, prefer ordinary pages, frequently revisited pages, then last-resort sites and agent tabs. Within each tier, use reclaimable bytes and idle time. The protected recent tabs go last, least recent first. |
| Preview budget | Keep recent and nearby previews at full resolution. Account for older previews at quarter size, discard the oldest until within budget, and never shrink or discard an image on display. |

[The Swift bridge](../Sources/Fast/PhantomTabs.swift) lends the library
value records for a synchronous call. The index holds IDs and positions.
The tab scheduler never receives page contents, addresses or WebKit objects.
The duplicate matcher separately borrows normalized, nonprivate address
bytes. The list scanner borrows the source text of filter lists. Rust
retains no pointers after returning. Swift owns
window membership, folders and permissions. It checks live activity,
drafts and whether a page changed before committing sleep. The memory
pressure handler still acts on one candidate at a time.

## Measurements on the M5 Pro

The optimized Swift test compared the same arrays of tab objects using
the original algorithms and the Rust bridge. The numbers are median
times per call across nine alternating batches after warmup. Each timing
includes converting Swift inputs and returning results. The lookup
measurement uses an already built index. It excludes the cost of
building a new index when the row changes.

| Operation | Swift | Rust via Swift | Ratio |
| --- | ---: | ---: | ---: |
| Order 256 tabs for Ctrl+Tab | 205.46 µs | 22.21 µs | 9.3× |
| Order 256 tabs including 32 split pairs | 472.98 µs | 26.12 µs | 18.1× |
| Plan memory use for 64 previews | 14.40 µs | 1.03 µs | 14.0× |
| Find a tab by ID in a stable 256-tab row | 2.082 µs | 0.064 µs | 32.5× |

The tests compare complete switch orders, including sleeping and
agent-owned pages, and both preview action lists. A separate comparison
of 10,000 generated groups found identical idle ordering and critical
pressure selection. Nine Rust tests, 164 Rust-enabled Swift tests,
74 Swift-only regression tests and 11 Python tests passed. These
measurements cover browser work around WebKit. They do
not predict a Speedometer score, video frame rate or battery life.

## Whole app comparison

On this Mac, I ran Phantom builds 202612141701 (Swift) and 202612141727
(Rust) in the order Swift, Rust, Rust, Swift, with no compiler running.
Each run used fresh profiles. In the keyboard test the switcher included
two live pages and 96 sleeping tabs. All four runs passed the checks for
walking forward and backward, canceling, landing twice, closing and
returning to the previous page. The request time includes the local
automation round trip and returning the list of tiles.

In a separate 120-tab window, 24 WebKit pages were live. Each run
selected 23 pages and revisited them in the same order. All 96 sleeping
tabs stayed asleep. No switch used a cached image. The reveal ends at
WebKit's presentation callback. Physical display latency is outside the
measurement.

| Across both runs per build | Swift | Rust |
| --- | ---: | ---: |
| Median Ctrl+Tab request, 40 samples | 4.49 ms | 4.43 ms |
| Median time to request display, 92 switches | 1.99 ms | 1.85 ms |
| Median wait for WebKit | 47.45 ms | 48.15 ms |
| Median selection to reveal | 50.81 ms | 50.64 ms |
| 95th percentile selection to reveal | 134.01 ms | 148.45 ms |
| Maximum selection to reveal | 182.75 ms | 201.15 ms |
| Time to load the 24 live pages, each run | 317.6 and 304.1 ms | 400.2 and 312.5 ms |

The much faster ordering and lookup operations saved fractions of a
millisecond. The typical reveal changed very little. The slow end and
the load batch were worse on the Rust build in this sample. Two launches
per build are insufficient to attribute that difference to the change.
In both builds, eight switches took over 90 ms. Most of that delay was
spent waiting for WebKit. The 200 ms batch-load goal remains unmet.

## Reproduce

With Xcode selected and Cargo on PATH, run from the repository root.

```sh
./build.sh phantom
YAB_TAB_BENCH=1 scripts/phantom-rust test --scratch-path .build/dev-optimized -Xswiftc -O --no-parallel --filter 'PhantomTabPolicyTests|BackgroundTabSwitchTests|TabStepTests|TabCloseTests|RecentTabsSleepTests|SleepSafetyTests|PageStillsTests'
python3 -B evals/phantom/verify.py "build/Yab Phantom.app"
python3 -B evals/phantom/tabs.py "build/Yab Phantom.app"
python3 -B evals/phantom/render.py "build/Yab Phantom.app" --restored 96
```

The build uses Cargo offline with a locked manifest. The helper includes
the archive digest in its link path so changing only Rust triggers a
new link. The verifier checks the 20 Rust functions in the signed
executable and tests WebKit with two conflicting engine preferences.
The last three commands launch separate disposable profiles.
