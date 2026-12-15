# Phantom browser policies

Phantom keeps system WebKit, the existing macOS interface and the existing
session format. Rust borrows arrays and now keeps a [per-window index](phantom-core.md) of tab values. Swift holds
the window, profile, tab, file, WebKit and image objects. No new service,
worker process or third-party Rust package is required.

| Area | What changes in Phantom | What stays in the host |
| --- | --- | --- |
| Tab lifecycle | Rust ranks live tabs, classifies sleeping rows and selects nearby tabs without waking them. It also handles the switcher, navigation and recent-tab fallback. | Swift owns the tab and validates the destination. WebKit restores the document. |
| Preview cache | The active split, two recent tabs, immediate live neighbors and adjacent spaces get priority. The three freshest previews stay whole. Older frames can shrink to half width and height. | Existing checks for owner, address, size, zoom, appearance and scroll still apply. An image currently on stage cannot be evicted by the budget. |
| Background resources | At most four idle probes or snapshots run per window, two in Energy Saver and one under warning pressure. Critical pressure stops new idle probes and leaves relief to the single-tab path. | Idle sleep remains opt-in. The queue checks ownership and visit and navigation changes. Existing checks protect drafts, downloads, calls and playing media. |
| Spaces and folders | Rust resolves linked descendants, orders switcher entries across spaces and computes which task-folder members are shown or held back. | Nested user folders, sealed state, membership and drag behavior remain in the app. |
| Session save and restore | The active tab and split partners are mapped against the filtered row. A missing partner drops the split. Rust rejects repeated members, self-pairs and nonfinite widths and clamps divider positions. | Swift chooses what may be saved, compares row identities without formatting UUIDs, and handles complex records, file writes, decoding and lazy restoration. Rust writes the session envelope and plain records. |
| Content filtering | The [Rust compiler](phantom-filters.md) converts network, hosts and cosmetic filters into ordered JSON for WebKit. | Swift decides which sources can add URL skips, validates navigation skips and handles compatibility conversion. WebKit compiles and enforces the lists. |
| Grouping and duplicates | The first eligible member of each full address group becomes its representative. URL fragments are ignored. Queries stay distinct. | Private tabs are excluded. A duplicate marker alone never closes a tab. |
| Downloads | Rust gates progress delivery separately for the downloads list and Finder, skips identical reports and passes new totals, restarts and completion promptly. | WebKit transfers bytes. Swift owns destinations, cancellation, locks, permission checks and finalization. |
| Extensions | Rust maps an offered row to its first occurrences. A burst of row changes schedules one next-turn check for extension-owned pages. | Profile and private access checks run before mapping. Existing WebKit worker events and activation order are preserved. |
| Process recovery | Rust bounds each repeated-crash history and evaluates CPU samples over the existing time window. A falling process counter starts a new window. | Simultaneous and requested exits remain exempt. Swift handles process identity checks, recovery and user decisions. |

See [workspace and terminal measurements](phantom-rows.md) for the
later changes to tab ordering, nested folders, splits and SwiftTerm.

## Measurement

Run the commands in [the build guide](phantom.md) with the test window
visible. The page workload is local. The repeatable switch test opens 96
sleeping tabs and 24 live pages, then switches to the same 23 destinations
twice in a seeded order. It checks that the sleeping set is unchanged
and every live page uses WebKit.

The first visual cover is the matching preview layer attachment or, on
a miss, the live reveal callback. The live reveal always requires a
painted WebKit page. The probe rejects unmatched owners, missing frames,
timeouts and ambiguous events. These are app timings. They exclude the
physical display and the input device.

## Results on the development Mac

The initial comparison used the existing Phantom build 202612141727 and
candidate 202612142140. Each had a new local test profile. The baseline
marked all 120 tabs as near and discarded full-size frames before reuse.
The candidate marked five near and reduced 21 of the 24 retained frames.
The memory figures cover retained previews only.

| Measurement | Earlier Phantom | Candidate |
| --- | ---: | ---: |
| Revisit preview hits | 0 / 23 | 23 / 23 |
| Previews retained after revisit | 13 | 24 |
| Retained preview memory | 244.94 MiB | 155.44 MiB |
| Median time to first cover on revisit | 42.16 ms | 0.27 ms |
| Median live reveal on revisit | 42.16 ms | 22.44 ms |
| 95th percentile live reveal on revisit | 76.50 ms | 72.52 ms |
| Slowest live reveal on revisit | 90.62 ms | 192.79 ms |
| Median live reveal on first pass | 45.06 ms | 61.17 ms |

One run per build, with compilation going on during the candidate run,
cannot establish a general latency improvement. The earlier build also
included local terminal features omitted from the browser-only branch.
The reliable finding is that the correct image was available for every
revisit within the same 256 MiB budget. The first pass and slowest live
reveal regressed in this sample. The preview timing does not imply that
WebKit is interactive in 0.27 ms.

Build 202612142156 adds cancellation for outstanding screenshots and
rechecks tab identity before applying groups. The regression test starts
a snapshot and immediately closes the tab's cache entry, clears all
entries or simulates critical pressure. Before cancellation, two of these
cases failed. After the change all three passed.

The final signed app passed the WebKit-only checks with both an environment
override and a stored preference requesting Chromium. In a 24-tab idle
sweep it kept the active and previous tabs awake, put 22 others to sleep
and loaded a selected sleeper in 54.8 ms on loopback. The 98-tab Ctrl+Tab
check measured a median request of 4.25 ms across 20 requests. Both runs
used disposable profiles. These single-run checks establish behavior.
They cannot establish an improvement in browsing speed or battery life.

## Verification

The native run passed 439 Swift Testing cases and 68 XCTest cases. The
ordinary Swift build passed 354 Swift Testing cases and 68 XCTest cases.
Both compiled the same 260,586 rules from all eight configured sources into
three WebKit lists. No rules were left over the cap. The real-list test
checks for a canceled unrestricted host block by comparing the full rule,
since an independent popup-only filter can still target the same host.
A separate fixture requires both popup and third-party rules to survive.

The Rust crate passed 21 tests and Clippy with warnings denied. The Python
measurement tools passed 13 tests. Run the Swift suites with
`SHIELD_LISTS` set to a directory containing the eight text files named
after [the configured sources](../Sources/Fast/ShieldLists.swift), for
example `easylist.txt`. Without that directory the live-list test skips.
The lists and browser profiles are excluded from the repository.

The optimized comparison in `PhantomTabPolicyTests` alternated nine
batches in Swift and Rust and included the bridge cost. The medians below
time only the operation named, without painting a page.

| Operation | Swift | Rust through Swift |
| --- | ---: | ---: |
| Order 256 tabs | 205.11 µs | 20.77 µs |
| Order 256 tabs including 32 pairs | 446.28 µs | 25.10 µs |
| Plan 64 previews | 13.66 µs | 0.97 µs |
| Find a tab in a warm 256-entry index | 2.40 µs | 0.064 µs |

## Background load comparison

With compilation finished and the display session locked, the
`--opening-only` workload ran in the order earlier, final, final, earlier.
Each run opened 24 heavy local pages in a fresh profile. Time runs from
sending the command to the last page's load event. The process counters
cover the first ten seconds of the workload.

| Build | Last load | CPU, percent of one core | Wakeups per second | Memory reported by the probe |
| --- | ---: | ---: | ---: | ---: |
| Earlier | 341.9 ms | 42.04 | 417 | 1344 MB |
| Final | 348.0 ms | 42.53 | 394 | 1341 MB |
| Final | 343.5 ms | 42.41 | 418 | 1341 MB |
| Earlier | 334.4 ms | 41.85 | 416 | 1343 MB |

This sample shows no improvement in the 24-page load time or CPU use.
Both builds missed the 200 ms goal. The locked session prevented a
second visible switch comparison and a valid scrolling and playback
measurement. No current Speedometer or battery-life claim follows from
these tests.

The native test run reported three delayed page or script releases in
addition to an intentionally held test object. The signed app was checked
separately by loading and closing 24 background tabs while keeping the
first page open. All 72 tracked objects were gone after 6.5 seconds,
with zero delayed releases reported. This short check leaves long-term
memory behavior unmeasured.
