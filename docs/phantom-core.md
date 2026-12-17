# Phantom's Rust browser core

Phantom uses the system WebKit engine. Each browser window now owns one
[Rust core](../Rust/PhantomTabs/src/browser.rs) for its lifetime. A regular
Yab build uses the original Swift paths and unmodified SwiftTerm.

## How a switch works

1. The [window bridge](../Sources/Fast/PhantomCore.swift) registers visible
   and parked tabs separately on first use. Rust stores IDs, slots, space
   positions, flags, split membership and recency. It holds no Swift object.
2. Touching a tab updates its entry in an ordered set. Sleeping, keeping,
   pinning, adopting and moving into a folder update eligibility. The
   active tab takes precedence even after a newer background tab opens.
3. Separate recency indexes cover the current workspace and parked tabs.
   A local walk reads the current index and split membership. A walk across
   spaces merges both indexes, resolving duplicate IDs in space order.
   Both skip hidden agents, sleeping pins and extra halves of splits.
4. For insertions, removals and moves, Swift checks the unchanged prefix
   and suffix by object identity. Rust validates the changed slice before
   it [moves the records](../Rust/PhantomTabs/src/browser/reorder.rs). Page
   owners, terminal activity and sleep deadlines follow their tabs. A
   replacement object with a reused ID forces a fresh registration. The
   index also maintains pin, kept and loose tab counts for the sidebar.
5. The [keyboard switcher](../Rust/PhantomTabs/src/switch_walk.rs) freezes
   the eligible order in Rust. Swift resolves only the current page of
   cards against a copy-on-write snapshot and checks live ownership on
   release. Preview tickets expire when the page changes. A separate
   attempt number protects the first frame of each switch.
6. When a tab closes, Rust ranks the previous page, opener and neighbors.
   Swift checks the live agent seal and requests the full list if the first
   eight are sealed. Mail can return straight to its own page. Closing the
   window releases its core.

The index lasts for the window's lifetime. Recovery after relaunch uses
the existing session files. The core keeps no second on-disk database.

## Routing page callbacks

The [page index](../Rust/PhantomTabs/src/browser/owners.rs) maps a live
page's temporary identity to its row position. Building, discarding or
replacing a page updates its entry. Inserting or removing tabs shifts
the affected positions. Small or short-lived rows can still use a direct
lookup before the index warms up.

Navigation and video callbacks check the current row, temporary pages
outside the row and parked spaces in that order. Playback controls and
agent prompts only count tabs in a row. Swift checks the live page or
tab object before acting on a returned position. When two copies of a
tab overlap, or a shared pin has no listed space, the browser consults
the live rows in their original order without combining all the tabs.
Page identities are local to the window and never enter session files.

If a second video replaces a picture-in-picture window before it becomes
visible, the first video can no longer finish entering that window. The
native WebKit bridge acknowledges the pending entry and delivers one close
to the original controller. A delayed callback for that presentation
cannot dismiss the replacement.

The [recovery policy](../Rust/PhantomTabs/src/page_recovery.rs) counts
isolated failures per window. The third isolated failure of the same tab
within a minute stops automatic reloading. Requested exits and failures
that affect multiple tabs together do not contribute. Swift rechecks the
page, navigation and recovery attempt when delayed work returns. WebKit
restores history and opens the address separately only if needed.

## Repeated updates

- [Keyboard navigation](../Rust/PhantomTabs/src/navigation.rs) checks the
  adjacent tab first. If it is hidden, Rust requests larger ranges up to
  32 tabs, wrapping once. Number badges need the first eight reachable
  tabs and the last one. Swift checks current folder and agent state
  on each key press.
- The [parked sidebar](../Rust/PhantomTabs/src/parked_pages.rs) compares
  the row prepared before a swipe with the row about to appear. It checks
  complete IDs, object identity, split order and which tabs travelled
  between spaces. Swift compares the labels and workspace appearance.
- A page can close another tab during its own close callback. After the
  callback, Rust looks up the current slot again. An unindexed row or a
  transfer with duplicate IDs uses the existing removal by ID.
- When focus moves, a [visit](../Rust/PhantomTabs/src/browser.rs) updates
  the recency and awake-time indexes directly. The tab keeps its page,
  opener and shell associations. A shifted tab can reuse its registration
  if the ID still identifies a unique member of the current row.
- [Back navigation](../Rust/PhantomTabs/src/transitions.rs) checks only
  tabs linked to a source. Links from one page share an indexed lookup.
  Rust returns the positions whose Back button availability changed,
  including links to a page in a Small Window.
- The tab index tracks shared pins, agents and shells as tabs open, move
  and close. The [activity panel](../Rust/PhantomTabs/src/agent_activity.rs)
  combines those positions with session state, preserving window order
  and treating terminals separately from ordinary pages grouped by site.
  Swift rechecks the owner and current page. A shell behind a web page
  stays attached to its tab.
- The [terminal display state](../Rust/PhantomTabs/src/terminal_display.rs)
  follows changes in foreground process, title, command and completion.
  Spinner updates can reuse the previous title. The sidebar observes
  message and indicator changes independently from progress.
- A [folder refresh](../Rust/PhantomTabs/src/folder_refresh.rs) indexes
  parents by object identity and repairs membership before laying out
  the row. Visitors keep their home folders. Current and parked pins
  retain distinct ownership even when a saved page ID reappears.
- One [command search](../Rust/PhantomTabs/src/target_search.rs) pass
  produces matches for folders, terminal workspaces, windows and chat
  projects. Native scoring handles names outside the supported alphabet.
- [Link rules](../Rust/PhantomTabs/src/link_routes.rs) have a reusable
  host and wildcard index. Rule edits and priority changes invalidate it.
  Swift parses URLs and verifies that a destination is available.
- The [floating video window](../Rust/PhantomTabs/src/media_polls.rs)
  has separate pending reads for progress, captions, chapters and subtitle
  tracks. A late answer cannot clear a newer request.
- [Page updates](../Rust/PhantomTabs/src/page_updates.rs) share one timer
  per tab for navigation, scroll settling and color confirmation. When
  several deadlines pass together, the host requests one sample. Rust
  measures brightness and groups similar colors directly from sRGB bytes.
  WebKit supplies the snapshot and macOS converts its color space.

## Ownership

| Area | What runs in Rust | What remains with Swift and macOS |
| --- | --- | --- |
| Persistent tab state | Current and parked rows, page ownership, incremental insertions and removals, focus, recency, selection ranges, bulk-close targets, Recently Closed retention, batch reopening and window undo plans | Tab objects, window lifetime, undo actions and page history |
| Page recovery | Failure history, termination policy, revival decisions and load scheduling | Navigation identity, timers, form contents, WebKit history and reloads |
| Switching and activation | Linked and new tab placement, keyboard visibility and numbering, activation attempts, opening markers, first-frame decisions, spare scheduling, cross-window transfers and handoffs, close order and Back button availability | Input, permissions, focus, waking and page attachment |
| [Terminal emulation and scrollback](phantom-grid.md) | [Streaming VT parser](phantom-terminal.md), batched output, SGR styles and colors, cursor motion, reverse wrapping, tab stops, scrollback and viewport movement, hyperlink marking, line advances, region shifts, line and display erase, rectangular fill, erase and overlapping copies, OSC 7501 reports, UTF-8 runs, packed row storage and edits, style and grapheme IDs, viewport resizing, row placement, trimming, wrap boundaries, mixed-width style runs, UTF-8 text export, [local PTY ownership and reconnect replay](phantom-terminal.md) | Private and shared terminal processes, dispatch to terminal handlers, scroll observers, prompt marks, native colors, grapheme segmentation, images and rendering |
| Terminal monitoring | [Foreground process state](../Rust/PhantomTabs/src/terminals/watch.rs), argument parsing, agent identification, prompt checks, [status indexing and priority](phantom-reports.md), title filtering and timer deduplication | One shared timer, Darwin process queries, displayed strings and native job notifications |
| [Background tasks](phantom-sleep.md) | Awake-time index, opener lookup, live activity policy, draft and timeout decisions, visit checks, probe scheduling, cancellation, concurrency limits, agent deadlines, cleanup eligibility and awake-page limits | Timer delivery, tab references, WebKit queries, snapshots and discard |
| [Previews](phantom-frames.md) | Refresh scheduling, capture attempts, viewport matching, frame ownership, recency, pressure eviction, reduction and residency changes | URL equality, WebKit snapshots, IOSurface operations, scaling and display |
| [Sessions](phantom-sessions.md) | JSON encoding and decoding, nested and live folders, tab eligibility, folder path resolution, identity checks, checkpoint routing, list keys, live and saved shared rows, split remapping, recovery file inventory and interrupted pin recovery | File access, atomic writes, compatibility decoding, WebKit restoration and profile selection |
| Content blocking | [Network and cosmetic rules](phantom-filters.md), cancellations, exception order, list budgets, WebKit JSON and navigation skip parsing, indexing and transforms | Subscription trust, regex captures, final URL validation, compatibility conversion and WebKit compilation |
| [Workspaces and folders](phantom-rows.md) | Space parking, visiting tabs, sidebar geometry, shared pin matching, pinned split grid, split editing, tab filing and folder moves, workspace close destinations, drag order, drag destinations, pin and row shifts, edge scrolling, swipe and wheel motion, pager header routing, nesting, disclosure and Tidy group planning | Folder objects, profile access, building paths and applying moves |
| [Memory pressure](phantom-sleep.md) | Process grouping, response timeouts, GPU cooldowns, memory shares, placement order, pressure budgets, retry expiry, eligible rows and priority tiers | Pressure source, live activity checks, process measurements and WebKit discard |
| [Media controls](../Rust/PhantomTabs/src/player.rs) | Playing and paused source order, promotion, handoff, [live and recorded media clocks](../Rust/PhantomTabs/src/tune.rs), reveal and expiration deadlines | Tab lookup, live playback state, artwork, timer delivery and controls |
| [Extensions](phantom-coordination.md) | Per-controller tab ownership, group membership, group placement, opening, closing, movement, merging property changes and activations | Profile access, private mode, folder names, event delivery and WebKit workers |
| [Downloads](phantom-coordination.md) | Transfer attempt IDs, progress batching across workers, window gauge, combined Dock progress, extension event routing, replay and worker deadlines | Network, files, permissions, observation, cancellation and WebKit payloads |
| [Tab, bookmark and command search](phantom-search.md) | Open page matching and recency, bookmark prefix index, library substring search, batched command scores, result ordering and deduplication | Privacy and split eligibility, live names, Unicode boundaries, catalog definitions, action availability, constructing and displaying results |

## Preparing pages

The [userscript index](../Rust/PhantomTabs/src/script_sites.rs) groups
installed script scopes by host suffix and wildcard stem. Rust returns
candidate slots in library order. Swift checks the active profile and
trial and skips private tabs, Developer Mode and safe mode. The script
wrapper still checks the full document URL. Unicode scopes or hosts
use the original Swift matcher.

Playback reports use a [Rust clock](../Rust/PhantomTabs/src/tune.rs).
When multiple requests arrive in one turn, the browser reads the page
once. Changing tracks invalidates older reads. A live ad keeps the
stream's position, and artwork can change even on a paused track.
Ending a playback session cancels its queued seeks and pause timer.
Callbacks check that they still belong to the same session.

## Icons during restore

The [Rust queue](../Rust/PhantomTabs/src/icons.rs) deduplicates public site
keys and admits up to four guesses at once. Swift rechecks the cache and
active requests at dispatch. Private tabs stay out of the queue. The cache
passes use counters to Rust to select the eviction cutoff. Image objects
and network requests stay in Swift.

## Build and data boundaries

Use the [Phantom build](phantom.md). The Rust crate has no external
dependencies. The C interface borrows inputs for one synchronous call.
Rust owns window handles, the frame cache index, terminal parsers,
terminal status indexes, extension indexes, detached
events, download queues, Dock totals, tab search records, bookmark
prefix indexes, encoded buffers, decoded rows and compiled filter lists until
Swift releases them. No pointer to an input buffer survives the call.
Swift copies the output into Data and releases the Rust allocation before
writing. A rejected encoding goes through JSONEncoder. Keep the session
parity test in sync when changing Session.Entry. See [session restoration](phantom-sessions.md)
for the read fallback, shared windows and recovery checks.

The Phantom builder verifies the SHA-256 hashes of 19 pinned SwiftTerm
1.99.6 files and generates a Swift compiler file overlay in the scratch
directory. The dependency checkout stays unchanged. Review the substitutions
and rerun the replay check before updating the pin. Raw terminal bytes may
contain sensitive data. Rust borrows each input buffer synchronously and
retains the partial command state needed across reads. The separate
status index holds validated OSC 7501 record IDs and flags.
The [transition checks](phantom-transitions.md) compare the two parsers
and exercise the same terminal jobs across workspace moves.

## Reproduce

Run from this checkout on a Mac with Xcode. The buffer comparison needs
both the regular Swift test products and the optimized Phantom products.
The live checks use disposable profiles. Keep the test window visible.

For page routing, recovery, group changes, tab geometry and rapid video
swaps, use the targeted suites below. The picture-in-picture check uses
two local canvas videos.

```sh
scripts/phantom-rust test --scratch-path .build/dev-optimized -Xswiftc -O --no-parallel --filter 'PhantomCoreTests|PhantomPageRecoveryTests|PhantomExtensionGroupsTests|StripWidthsTests|StripShutTests|FloatPiPTests|PiPCloseDeliveryTests'
```

For the broader session, terminal and switcher checks, run the following.

```sh
swift test --filter PhantomTests
YAB_TAB_BENCH=1 scripts/phantom-rust test --scratch-path .build/dev-optimized -Xswiftc -O --no-parallel --filter 'PhantomSessionTests|PhantomKeptTests|PhantomWorkspaceTests|PhantomTransitionTests|PhantomCoreTests|PhantomRowTests|PhantomTabPolicyTests|PhantomTests'
./build.sh phantom
bash evals/phantom/terminal-buffer.sh
python3 -B evals/phantom/verify.py "build/Yab Phantom.app"
python3 -B evals/phantom/terminals.py "build/Yab Phantom.app"
python3 -B evals/phantom/coordination.py "build/Yab Phantom.app"
python3 -B evals/phantom/sessions.py "build/Yab Phantom.app"
python3 -B evals/phantom/sessions.py "build/Yab Phantom.app" --recovery
python3 -B evals/phantom/tabs.py "build/Yab Phantom.app" --restored 510
python3 -B evals/phantom/lifecycle.py "build/Yab Phantom.app"
python3 -B evals/phantom/pressure.py "build/Yab Phantom.app"
python3 -B evals/phantom/frames.py "build/Yab Phantom.app"
```

The comparison inside PhantomCoreTests measures repeated queries against
an already indexed row. It alternates the reference and current code, drops
one warmup and reports the median of nine samples. Session timing excludes
disk I/O. The separate tabs.py test includes the automation round trip,
switcher work and serialization of the returned tiles. It checks both
directions, cancel, landing, close and which pages remained asleep.

## Callback and workspace checks on December 16, 2026

In the two-video WebKit test, replacing a floating video before it
entered left the first request pending. The test timed out twice. After
the handoff change, `FloatPiPTests.onePictureAtATime` completed both
switches in the Swift and Phantom builds. The group listener test also
reproduced an extra move event after a silent space change. It now
receives an empty move list for that sequence.

Signed Phantom build 202612161328 kept all four shell jobs running
through workspace closure and closing 96 web tabs. Closing two terminals
stopped only those jobs. A separate relaunch restored 512 tab IDs and
selected tab 450. The extension check retained 256 sleeping tab IDs and
delivered eight download events across three transfers and a cancellation.
These checks used disposable profiles.

## Local measurements at c5c63bb

The 512-tab in-process benchmark used three optimized runs after the builds
finished. The table gives the median of those runs in microseconds per call.
The reference switcher rebuilt its Rust input from Swift objects each time.
The new switcher used the warm window index. The session row contained
512 plain records and used the same tab IDs, URLs, titles and timestamps
on both paths.

| Operation | Reference (µs) | Window core (µs) |
| --- | ---: | ---: |
| First 12 eligible tabs | 78.37 | 0.94 |
| Full switcher list | 89.51 | 11.63 |
| Session encoding | 691.30 | 101.67 |

The buffer replay fed 2,048 generated lines in uneven chunks. Both builds
produced identical bytes after scrollback rollover, alternate screen entry
and exit, trimming, reflow and clearing. A separate live test kept all 16
original shell jobs running through a 96-tab close and a workspace transfer.
The split stayed intact. After closing two terminals, precisely the other
14 jobs continued to update.

These tests measure the selected operations. They do not establish
whole-browser speedups, energy consumption or battery life.

### Signed app comparison

The four runs used the previous build at 98068e7, the candidate twice,
then the previous build once more. Each fresh profile had 510 sleeping
pages and two live WebKit pages. All four passed the navigation checks.
Across 40 measured requests per build, the median switcher request went
from 16.16 to 16.00 ms. The 95th percentile went from 18.13 to 19.14 ms.
The median difference was smaller than the spread between baseline runs.
This measures an automation request and its 512-tile reply, not the time
until the selected page is painted.

The official Speedometer 3.1 page reported 59.9 ± 5.7 at 1264 × 786.
One of five focus samples failed, so the harness rejected the run. A
retry timed out loading the page. There is no validated score for this
change.
