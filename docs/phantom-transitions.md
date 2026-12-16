# Tab transitions and terminal parsing in Phantom

## What runs in Rust

The [window index](../Rust/PhantomTabs/src/browser.rs) now handles contiguous
inserts and deletes, including batches. Inserting in the middle still
updates the positions and recency keys of the following tabs. A shifted
tab can use its ID to update the right slot. The Swift bridge drops a
removed object's registration before a later tab can reuse its ID. A test
compares 80 alternating edits against fresh snapshots and checks that the
index was built once.

The index stores the source of a linked tab for placement and a separate
list of tabs the user recently left. A page opened in the background can
affect the switcher without displacing a recently visited page from sleep
protection. The [switcher](../Rust/PhantomTabs/src/activation.rs) keeps the
same order during a keyboard walk, even if a page gets a newer timestamp.
On repeated closes the opener and nearest eligible neighbors take priority.
Swift checks live access before selecting a page.

The [activation policy](../Rust/PhantomTabs/src/page_activation.rs)
distinguishes a repeated selection, a canceled switch, a Mail pin and
a sleeping page eligible for a window handoff. It also decides when
to wait for a frame and when to warm or drop a spare page. The
[bridge](../Sources/Fast/PhantomPageActivation.swift) leaves data store
identity, native view ownership and extension compatibility with the
browser. A page borrowing a spare WebKit process must use HTTP or HTTPS.

For a [window handoff](../Rust/PhantomTabs/src/handoff.rs), Rust checks
the tab's role and destination and chooses where focus lands in both
windows. Swift checks object identity and data store identity. Picking a
sleeping copy can bring over the existing page, including an ongoing
call. An explicit move that would replace a live document, call or shell
is declined before either window changes. A terminal moves as its original
tab and cannot serve as a sleeping copy.

For a [space transfer](../Rust/PhantomTabs/src/transitions.rs), Swift
provides the current access decisions and folder identities. Rust expands
the selection by split partner, checks which subtrees are moving in full
and picks the remaining selection. Only a complete pair travels as a pair.
Rust also orders the destination and the restored session. Swift retains
the live pages, terminal sessions and undo records.

A Back button refresh used to search the entire row for each linked tab.
Rust builds a set of available source IDs, including pages in small windows,
and returns just the positions whose eligibility changed.

## Terminal compatibility

The [streaming parser](phantom-terminal.md) decodes complete and split
CSI sequences in Rust. Agent status reports use OSC 7501.
Rust checks IDs, repeated fields, progress, base64 and UTF-8 before SwiftTerm
updates an agent's record. The [status index](phantom-reports.md) keeps
validated IDs and flags for live records.

The [replay](../evals/phantom/terminal-buffer.sh) compares the original and
Phantom builds of the pinned SwiftTerm dependency. The outputs matched for
521 cursor and formatting frames, 16 reports and a 2,048-line scrollback
replay covering rollover, the alternate screen, trimming, reflow and clear.
The replay includes sequences split across reads, invalid IDs and malformed
text. SwiftTerm manages the PTY and drawing. The [grid bridge](phantom-grid.md) now handles bulk cell writes and reflow in Rust.

## Measuring the change

Follow the [build and test steps](phantom-core.md#reproduce). For just the
transition benchmark, run the following command three times on a quiet Mac
after building the optimized tests.

```sh
YAB_TAB_BENCH=1 scripts/phantom-rust test --scratch-path .build/dev-optimized -Xswiftc -O --skip-build --no-parallel --filter PhantomTransitionTests
```

[PhantomTransitionTests](../Tests/FastTests/PhantomTransitionTests.swift)
uses 512 sleeping tabs in groups of eight. Each of the 448 linked pages
points to its predecessor. The benchmark alternates the previous
algorithms and the new implementation with a warm window index. It checks
equivalent results, discards a warmup and reports the median of nine
samples per run.
Timings include the Swift bridge. No page was built during the benchmark.

The numbers below are medians of the three runs, in microseconds per call.
The placement reference rebuilt two Swift arrays and called the existing
Rust planner. The sleep reference built an open ID set on each call and
read the recent list through the current bridge. The Back button reference
searched the row for each link.

| Operation on 512 tabs | Reference (µs) | Indexed or batched (µs) |
| --- | ---: | ---: |
| Choose a linked tab's insertion point | 60.025 | 0.265 |
| Find recent tabs to protect from sleep | 34.258 | 0.197 |
| Refresh Back button availability for all linked tabs | 9,393.876 | 63.146 |

### Terminal replay timing

The measurements below used `evals/phantom/terminal-compare.sh` at
`76ff3a1`. The current script isolates [record storage](phantom-reports.md).
The original script compiles two versions of the same SwiftTerm checkout with the
same whole-module optimization flags. Both use Rust for the byte scanner
and ring buffer. Only the second uses the new CSI and OSC 7501 parsers.
The script checks the imported symbols and compares replay output before
timing. It feeds 4 KiB chunks to a terminal in memory. This excludes the
shell process, window drawing and display refresh.

Each run reports the median of nine repetitions after warmup. The run
order was previous, current, current, previous. Both runs are shown.

| Generated input | Previous (ms) | Current (ms) |
| --- | ---: | ---: |
| 8,192 cursor and color updates | 0.964, 0.941 | 0.864, 0.896 |
| 4,096 agent status reports across 16 IDs | 8.649, 9.305 | 5.426, 5.187 |

### Signed app checks

The separate Phantom app passed signature, hardened runtime, entitlements,
Rust symbol and WebKit packaging checks. All 72 tracked objects were
released after closing 24 background tabs. The idle sweep put 22 of 24
pages to sleep, preserved the active and recent pages and woke a page in
WebKit.

The [terminal workload](../evals/phantom/terminals.py) started 16 local
test jobs. All survived closing 96 sleeping web tabs. Closing two terminal
tabs left the other 14 original jobs updating. A workspace round trip
between windows kept the split intact. The test detected a blocked job
and observed zero restarts. These were generated shell sessions.

### Comparing signed builds

Both comparisons used the signed builds at `c5c63bb` and this revision.
Each started in a fresh profile with local pages. The run order for each
comparison was previous, current, current, previous.

```sh
python3 -B evals/phantom/tabs.py "build/Yab Phantom.app" --restored 510
python3 -B evals/phantom/render.py "build/Yab Phantom.app" --restored 488
```

The switcher test used two live WebKit pages and 510 sleeping pages.
The median of 40 requests went from 18.22 to 18.02 ms. The 95th percentile
went from 21.16 to 19.79 ms. The two baseline medians were 18.55 and
17.79 ms. The change in the pooled median was smaller than that spread.
These requests include the test tool round trip and all 512 returned
tiles. All runs passed navigation, cancel, close and sleep checks.

The reveal test used 24 live WebKit pages and 488 sleeping pages. It
selected one live anchor, visited the other 23 pages in a fixed shuffled
order and then revisited them. Each build had 46 first visits and 46
revisits. All revisits had a matching preview. The 488 sleepers stayed
asleep. The test records the time from selection to layer attachment
and to a live painted page callback. Physical display latency is excluded.

| Time in ms | Previous median | Current median | Previous p95 | Current p95 |
| --- | ---: | ---: | ---: | ---: |
| First visit to live reveal | 76.68 | 76.25 | 90.49 | 106.67 |
| Revisit to preview | 0.51 | 0.47 | 0.64 | 0.61 |
| Revisit to live reveal | 38.47 | 38.84 | 206.36 | 216.13 |

The biggest measured savings were in row processing and agent status
parsing. Live reveal medians changed little, and the 95th percentile for
live pages was slower on both passes. Two runs per build give limited
evidence about slow switches. This comparison does not establish an
improvement in overall browsing speed, Speedometer or battery life.
