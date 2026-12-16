# Phantom workspaces and terminals

Phantom uses the same SwiftTerm tabs, terminal workspaces and WebKit pages
as the local terminal build. The Rust code plans changes over borrowed
values. Swift owns the actual tabs and applies each plan on the main actor.
A tab keeps its shell and its native view when it changes position.

## Behavior

| Operation | How it works |
| --- | --- |
| Sidebar drag layout | Swift identifies folders and supplies their paths. [Rust](../Rust/PhantomTabs/src/folder_slots.rs) places the rows for both the current and proposed layouts, including split tabs sharing a row, empty folders, hidden members and the divider. |
| Folder membership | Swift records each distinct parent chain once. Rust counts memberships and fills contiguous runs in first-appearance order. Visiting tabs stay out of the local folder list. |
| Row order | Rust builds the kept and current-day trees, attaching each child at its first appearance. Shared pins lead local pins. Task members follow the regular tabs. An ordered row needs no assignment. |
| [Space switching](../Rust/PhantomTabs/src/parking.rs) | Rust separates tabs staying in their space, traveling with a task, joining shared pins or waiting in the pin row. It indexes both sides of a split together and remembers which page was in front. Swift keeps the live tab objects, their profiles and their shells. |
| [Sidebar layout](../Rust/PhantomTabs/src/column.rs) | Rust indexes the last visible member of each folder, places empty children, computes disclosure and drag positions, and projects pinned pairs on neighboring pages. Swift supplies the row sizes and draws the returned positions. |
| [Keyboard and drag navigation](../Rust/PhantomTabs/src/navigation.rs) | Tab stepping and numbered shortcuts pass sealed tasks and closed ancestors. A drag or nudge respects the pin boundary and keeps partners together. Recently Closed keeps the latest batch whole and removes older tabs in one pass. |
| [Shared pins](../Rust/PhantomTabs/src/pins.rs) | When sharing starts, Rust matches each incoming pin to one local tab by ID, then address. Later updates match only shared IDs. Swift keeps live terminal pins and their local splits when a saved list omits them. An incoming split takes precedence if it uses the same web tab. |
| [Put Away and Reopen](../Rust/PhantomTabs/src/reopen.rs) | Rust partitions a row into survivors and closing slots. The visible split, terminal tabs, pins and kept tabs stay in place. It plans the batch insertion and folder membership against the current row. Swift publishes the row once and keeps restored pages asleep for Clear’s Undo. |
| [Window undo](../Rust/PhantomTabs/src/undo.rs) | Rust skips expired actions and already reopened tabs. It resolves saved IDs against live tabs and profile replacements, places new tabs in their current sections and repairs splits. Swift applies the saved attributes and runs the undo action. |
| Nested folders | Rust chooses the deepest owner, determines which headers are visible and computes the display order per root. A carried folder suppresses its entire subtree. An asking tab can appear under a closed folder. |
| [Split edits](../Rust/PhantomTabs/src/splits.rs) | Rust orders a new pair, inserts copies of filed pages, replaces a half and swaps sides. It finds the most recently used eligible neighbor in row order. Swift attaches views and applies the result together with pair membership. |
| [Filing tabs](../Rust/PhantomTabs/src/filing.rs) | Swift identifies live selections, their split partners and folder ancestors. Rust returns the row order and moving range for keeping, releasing, filing, unfiling and moving entire folders. An old drag cannot claim a replacement tab with the same saved ID. |
| [Pinned splits](../Rust/PhantomTabs/src/pin_grid.rs) | Each Rust window caches one grid cell per pin or split. Front row edits, pin changes and split updates invalidate it. Touching a tab or changing a parked row leaves the grid intact. Drag positions map back to tab slots, keeping pinned pairs together. |
| Split repair | Rust computes positions once, drops missing pairs, and moves each later half behind its earlier one. A reversal also reverses the divider share. An ambiguous row uses the existing sequential repair. The pair index expires whenever the pairs change. |
| [Multiple selections](../Rust/PhantomTabs/src/browser/bulk.rs) | Rust looks up picks by ID, drops removed tabs and returns the chosen slots in row order. Shift-click uses the inclusive range in either direction. Side-close commands protect pins, kept tabs and the active and selected splits. Swift checks live calls and agent seals. |
| [Tidy tabs](../Rust/PhantomTabs/src/grouping.rs) | Rust validates tab numbers and resolves duplicates. A single surviving member cannot reserve a tab. When a reply arrives, Swift checks object identity and eligibility. Rust plans folders in current row order. Swift retains model access and undo. |
| Drag and bulk close | Rust moves split partners together and rejects incomplete or repeated IDs when reordering loose tabs. For a bulk close it finds a landing first. A new snapshot after selection preserves original undo positions. Pins and kept tabs rest. Sealed tabs remain untouched. |
| [Automatic cleanup and Clear](../Rust/PhantomTabs/src/tidy.rs) | Rust checks last use across windows, excludes protected tabs and keeps recent search folders together during automatic cleanup. Manual Clear can remove individual members. Swift rechecks the original tab objects and workspace after the animation. |
| Terminal activity | The shared one-second monitor keeps weak references. Rust decides when to refresh foreground process and working directory data. A blocked request has priority over a failure, then working, done and idle. Repeated status updates leave acknowledged alerts cleared. |
| Workspace navigation | Rust orders regular spaces, Mail, Terminal and workspace pages. It uses the same workspace order for dragging marks and selecting the left neighbor on close. Closing the first workspace returns to Terminal. Closing a background workspace leaves the selection alone. A header swipe can skip other workspaces. Private windows retain their single-page rule. |
| Moving terminals | Rust selects local terminal tabs and keeps a pair together when both halves move to the same parked workspace. Private tabs, visiting tabs and web pages stay in place. Swift moves the existing sessions between windows. |

The [Phantom terminal overlay](phantom-core.md) lends raw terminal output
to Rust for [streaming control sequences](phantom-terminal.md), cursor
movement, styling and OSC 7501 program status.
The [record index](phantom-reports.md) retains validated status IDs and flags.
See the [replay checks](phantom-transitions.md).
SwiftTerm owns the PTY and drawing. Rust owns [packed rows and their lookup tables](phantom-grid.md). The status
policy receives numeric process groups and state codes. The OS supplies the
foreground process group. There is no new daemon or polling thread.

Closing a workspace switches directly to its neighbor without changing the
Spaces preference. The cleanup for disabling Spaces keeps Terminal pages
and rows containing live shells. Age-based cleanup also skips terminal
tabs. The delete confirmation checks parked rows in other windows before
treating a workspace as empty. Confirming a deletion ends that workspace's
processes. Undo cannot restart a terminated process.

Both live and pictured transitions use the same Rust decision about when
to keep the Terminal heading visible. A slide within Terminal moves the
workspace below the heading. A slide into another space moves the full page.

## Moving between workspaces and dragging tabs

The [gesture calculations](../Rust/PhantomTabs/src/paging.rs) use the
same motion rules for a workspace swipe and its release. Rust computes
edge resistance, recent speed, landing direction and spring position.
Each wheel gesture has independent state. AppKit still supplies events,
accessibility settings, drawing and animation timing. The Terminal
heading keeps its existing boundary during a slide or reversal.

For a tab drag, the [Rust planner](../Rust/PhantomTabs/src/drag.rs)
counts the rows and folder headers above each possible landing. It
keeps split partners together, ranks folder depth ties and computes
the offsets for displaced rows and pins. During a draw, the column
shares one set of shifts across the visible cells. That set expires
when the synchronous drawing loop returns.

The horizontal [tab strip](../Rust/PhantomTabs/src/strip.rs) takes
measured widths from AppKit. Rust allocates title space, places each
folder heading once and computes the drag slots for tabs, splits and
folders. The drag target uses the same positions that determined the
overlap. Arriving workspaces reuse the same ordering rules for folded
folders, pinned tabs and the divider.

## Reproducing the checks

Use the toolchain described in [the build guide](phantom.md). Run from the
checkout root with a macOS login session. The integration benchmark uses a
fresh profile and a generated local job. It makes no paid agent calls.

```sh
./build.sh phantom
YAB_TAB_BENCH=1 scripts/phantom-rust test --scratch-path .build/dev-optimized -Xswiftc -O --no-parallel --filter 'PhantomRowTests|PhantomCoreTests|PhantomWorkspaceTests|TidyTabsTests|TidyAnswerRangeTests|ClearTests|EmptyFolderDragTests|SplitTests|SplitPinTests|PhantomTests|KeptOnlySpaceTests|FieldCommandLeadTests|TerminalRetentionTests|TerminalWorkspaceCloseTests|PagerStageTests'
python3 -B evals/phantom/verify.py "build/Yab Phantom.app"
python3 -B evals/phantom/terminals.py "build/Yab Phantom.app"
python3 -B evals/phantom/terminals.py "build/Yab Phantom.app" --mirroring
python3 -B evals/phantom/terminals.py "build/Yab Phantom.app" --pins
python3 -B evals/phantom/terminals.py "build/Yab Phantom.app" --commands
```

For the terminal comparison, use the same test script against a second
app built from `e5e3255`, which includes the terminal changes and the
earlier tab scheduler. The job prints colored text, titles and OSC 7501
status events, and updates a file named for its process ID. Each terminal
must start exactly one job. The probe follows each job by process ID
through bulk close, tab moves and a window round trip.

### Workspace close regression on December 16, 2026

Run `python3 -B evals/phantom/terminals.py "build/Yab Phantom.app" --count 4`.
This starts four synthetic local jobs in Workspace 1 with ordinary Spaces
off, creates Workspace 2 and closes it. A distinct file per process records
whether that same job is still writing.

| Result after closing Workspace 2 | Build 202612160813 | Build 202612160900 |
| --- | --- | --- |
| Selected page | Personal | Workspace 1 |
| Original terminal tabs visible on the selected page | 0 | 4 |
| Original jobs still writing | 1 | 4 |
| Close request | Timed out | Returned |

In the new build, closing 96 background web tabs kept the four shells
running. Explicitly closing two terminals stopped only their jobs. The
remaining split pair kept its tab IDs and running processes through a
window transfer and return.

Build 202612161015 repeated this check with two additional cleanup
passes. The probe aged background tabs by 48 hours and then used Clear
on fresh tabs. Each pass removed its two sleeping web pages. All four
original jobs kept writing and the foreground web page stayed open.

The pictured pager test uses color markers for the title and workspace
rows. Halfway through a swipe, the moving pictures contained 800 title
pixels before holding the live heading and zero afterward. All 800
workspace pixels remained visible. The test also changes the header
height during the slide and reverses out of the Terminal group.

### Closing tabs from another window on December 16, 2026

Run the terminal check above with `--mirroring`. Enable today's tabs in
every window, start a job, then navigate its tab to a local web page.
The shell remains available through Back. Open an ordinary web tab and
a second window. Close the pages that appeared in the second window.

| Result | Build 202612160900 | Build 202612160936 |
| --- | --- | --- |
| Page with a shell behind it appeared in the second window | Yes | No |
| Original tab and process survived | No | Yes |
| Ordinary web tab closed in both windows | Yes | Yes |

The probe checks the tab ID, displayed URL and the original process's
heartbeat. A replacement process would create a second file and fail
the check.

### Shared terminal pins and command labels on December 16, 2026

The `--pins` check starts two jobs, pins their tabs, and turns on
In Every Space. A second window then pins a local web page. The probe
checks that the web pin reaches the first window, that the terminal
tabs stay local, and that both original processes keep writing.

| Check | Build 202612161015 | Build 202612161023 |
| --- | --- | --- |
| Enabling shared pins | Timed out | Returned |
| Original jobs still writing | 0 of 2 | 2 of 2 |
| Second window's web pin propagated | Could not reach this step | Yes |

The `--commands` check uses local shell scripts. Both builds recognized
the Claude Code, Codex and Gemini names. The earlier build failed to
display the expected command when an argument was empty. The new build
preserved the empty argument and returned to the directory label at the
prompt. The probe never prints unexpected command text.

Build 202612161059 also exercised a live pair. Filing a single half
kept both in the same folder. Releasing the other half returned both
to the loose tabs. The pair survived pinning, two window resizes,
unpinning and a transfer to another window and back. The original
two jobs kept updating throughout the check.

### Earlier live app results

Both the original terminal build and the signed Rust build passed the same
test. These were local shells with synthetic output. No real Claude Code
or Codex account was connected.

| Check | Swift baseline | Rust build |
| --- | ---: | ---: |
| Original jobs after closing 96 web tabs | 16 of 16 | 16 of 16 |
| Jobs restarted | 0 | 0 |
| Original jobs active after closing two specific terminals | 14 of 14 | 14 of 14 |
| Blocked workspace reported | Pass | Pass |
| Split and tab IDs preserved across window transfer | Pass | Pass |

The signed app also passed WebKit-only checks with an environment
override and a stored engine choice. After closing 24 web tabs, none of
the 72 tracked objects were still alive. In the separate sleep test, 22 of
24 tabs slept and the selected sleeper resumed in WebKit.

## Measuring the workspace algorithms

The optimized test compares the original Swift algorithms and the Rust
calls in the same executable. Both use the same 512 restored tab objects.
The folder fixture has 12 roots and 72 child folders. The split fixture
has 192 separated pairs. One warm-up round precedes nine timed rounds
with alternating execution order. The median includes Swift input
conversion, Rust planning and construction of Swift results. The tests
check that no WebKit pages are created.

After compilation finished, the comparison ran three times. The table
shows the median of the three run medians for each implementation.

| 512-tab operation | Swift | Rust through Swift | Ratio |
| --- | ---: | ---: | ---: |
| Build folder membership and order the row | 5.799 ms | 0.163 ms | 35.6x |
| Compute nested folder visibility and headers | 0.719 ms | 0.163 ms | 4.4x |
| Repair 192 separated split pairs | 3.458 ms | 0.024 ms | 145.9x |

The split fixture intentionally separates every pair. An ordinary row with
few pairs has less work to save. These timings isolate workspace operations.
Page rendering, website load time, battery life and Speedometer require
separate measurements.

## Ctrl+Tab in the signed apps

The `evals/phantom/tabs.py` test starts with 96 sleeping tabs and two live
pages. Both builds already use the earlier Rust switcher. Four fresh
profiles ran in the order baseline, new build, new build, baseline.
Each profile supplied 20 timed step requests after warm-up. Each run
checked both landings, the active page after close and the sleeping set.

| Build | Run medians | Median of 40 requests |
| --- | ---: | ---: |
| Terminal baseline | 4.229 ms, 4.130 ms | 4.174 ms |
| Rust workspace build | 4.100 ms, 4.178 ms | 4.114 ms |

The difference is within the run-to-run variation. This measures a switcher
request through the test interface. It does not measure a painted frame.
No general Ctrl+Tab speedup is established.
