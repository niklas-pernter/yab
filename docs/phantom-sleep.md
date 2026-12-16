# Idle tabs and memory pressure in Phantom

Each window keeps an ordered set of live tabs inside the Rust browser core.
A restored page enters this set when it wakes. Sleeping removes it. A visit
updates its position on the Mac's awake clock. Time with the lid closed
does not count toward the deadline. The switcher still uses wall time.

The idle timer reads from the oldest entry up to the deadline. Rust skips
recent and frequently revisited pages. Clock ties use the original window
and parked row order. The host resolves returned positions against the
same tab IDs. During a space transfer, a parked row can have no space in
the switcher yet. Phantom uses a full snapshot during that interval.

Sign-in popups can hold a page open. The core indexes children in the
current row by opener ID. Swift checks whether the child is still waiting
for that opener, including the site and the ten-minute timeout. A separate
window is still checked directly.

## From a candidate to a sleeping tab

1. The [Rust policy](../Rust/PhantomTabs/src/suspension.rs) checks the active
   page, split, loading state, audio and picture in picture. It can rule
   out protected pins and kept tabs before asking Swift to query WebKit.
   Calls, downloads, agent activity, sign-ins and site settings still take
   precedence over a preference the caller can waive.
2. Rust replaces the waiting list and excludes duplicate and running IDs.
   The limit is four ordinary probes, two while saving power, one under a
   memory warning and zero new idle probes during critical pressure.
3. Swift holds waiting tabs weakly. Before starting work it checks ownership,
   document revision, visits, awake time and the five most recently used
   open tabs. Closed entries in the visit list cannot consume those slots.
4. Swift checks for unsaved work. Rust distinguishes a clean reply, a
   draft and a timeout. It checks the current owner, document and visit
   on each callback. Returning to a page while the draft check runs
   cancels automatic sleep even if the user has already left again.
   Each reply releases its own Rust attempt token. Stopping the watcher
   invalidates tokens, including replies that arrive after cancellation.

The [sweep planner](../Rust/PhantomTabs/src/idle_sweep.rs) skips tabs
that own a terminal session, including a shell behind a web page.
The idle timer preserves idle order within each engine's queue.

Critical pressure is separate from the idle queue. Rust excludes
sleeping pages, recently refused candidates and pages inside the ten-minute
grace period. It requests live checks for the highest priority candidates
first. If none qualify or a notification permission lowers their priority,
it reevaluates which pages to check next. A single candidate or a decision by
recency alone skips the WebKit process census. For a contested tier, Swift
reads process shares once and Rust compares weights, then idle time and
row order. Relief still acts on one page at a time.

A native terminal session belongs to its tab. WebKit can release the
backing page while the terminal process, view and scrollback stay alive.
If a tab with a running shell navigates to a web page, Phantom keeps
that document awake so Back can return to the same terminal. The
pressure test checks that the original jobs keep writing across both
pressure and reselection.

## Agent tab cleanup

The [Rust scheduler](../Rust/PhantomTabs/src/agent_cleanup.rs) tracks the
wait, loading grace period and pending inspection for each agent tab.
A pass reads each window once and indexes its opener relationships.
A tab listed in two windows during a transfer cannot be closed by that
pass. Returning to the tab or changing the cleanup interval cancels its
inspection and restarts the wait.

The [native check](../Sources/Fast/AgentTabCleanup.swift) confirms the
same owner, task generation, page, navigation and visit before applying
a reply. A late callback cannot consume a newer request. Terminal tabs,
active captures, chats and downloads stay protected. The separate limit
on awake agent pages selects the oldest eligible excess pages before
the browser checks whether they can sleep.

## Process monitoring

The [process planner](../Rust/PhantomTabs/src/processes.rs) groups tabs
by process ID and computes per-page memory shares. A group that contains
an agent also includes its ordinary tabs. Missing ownership information
disables share estimates. The watcher reads system pressure once per
pass and checks recent tabs only when a process exceeds the limit.
Swift checks live page protections before any release.

The [responsiveness monitor](../Rust/PhantomTabs/src/stuck.rs) uses a
single native sample of CPU time and memory for each process in a sweep.
Rust tracks rolling CPU use, pending requests, missed responses and
the cooldown for a busy GPU. A late reply cannot answer a newer request.
A delayed main thread or a changed navigation cancels a timeout decision.
Before stopping an unresponsive renderer, Swift checks ownership again
across windows and popups. A shared process stays alive while another
view needs it. A worker over its emergency budget can waive the loading
check only after the other protections have passed.

At the process limit Rust orders WebKit candidates by page count.
Swift excludes media sites, checks the site of every page in a candidate
and requires the chosen view to use the requested data store.

## Reproduce

Run on macOS with Xcode from this checkout. The live probes use a fresh
profile, a loopback server and an override in the test browser. They do
not put the Mac under actual memory pressure.

```sh
YAB_SLEEP_BENCH=1 scripts/phantom-rust test --scratch-path .build/dev-optimized -Xswiftc -O --jobs 6 --no-parallel --filter PhantomSleepTests
./build.sh phantom
python3 -B evals/phantom/pressure.py "build/Yab Phantom.app"
python3 -B evals/phantom/terminals.py "build/Yab Phantom.app" --sleep
python3 -B evals/phantom/pressure.py "build/Yab Phantom.app" --measure
python3 -B evals/phantom/lifecycle.py "build/Yab Phantom.app"
```

## Live checks on December 16, 2026

Build 202612161059 released three WebKit backing pages under simulated
critical pressure. All four original jobs kept writing and could be
reselected. The 12 eligible web tabs slept, all 192 restored pages
remained asleep, and the foreground page and an unsaved draft survived.
Warning pressure and recent visits each resulted in zero discards.

In a separate check, a terminal tab opened a local web page. A sleep
request for that tab succeeded on build 202612161023. On build
202612161059 the terminal protection kept the document awake. After
an ordinary tab closed in a second window, Back returned to the
original shell and its process continued writing.

## Measurements on December 15, 2026

The optimized in-process comparison used 504 restored tabs, eight loaded
WebKit pages and a warm index. Both variants checked the same live page
protections. The reference rebuilt the full row and used the earlier
eager process census for pressure. Each run alternated their order,
discarded two warmups and took the median of 24 batches. The table gives
the median of three runs in microseconds of main-thread CPU per call.

| Operation | Full row | Indexed |
| --- | ---: | ---: |
| Idle sweep, no eligible page | 100.33 | 0.20 |
| Idle sweep, seven eligible pages | 112.67 | 7.07 |
| Pressure check, no eligible page | 123.58 | 0.26 |

Each idle batch contained 16 checks and each pressure batch contained
eight. These timings exclude building and maintaining the index, timer
delivery, draft probes, snapshots and the actual discard. Even the largest
absolute difference here is a fraction of a millisecond.

### Signed apps with 512 tabs

The second comparison used signed WebKit builds 202612151526 at
`9cd061b` and 202612151603 with the index. The six launches ran in
the order old, new, new, old, old, new. Each fresh profile had 504
sleeping pages aged past the grace period and eight recently loaded
pages. No page was eligible. Each run issued 20 warmups followed by
400 simulated critical pressure requests. Both builds preserved the
live, sleeping and foreground sets.

| Microseconds per request, median of three runs | Previous | Indexed |
| --- | ---: | ---: |
| Median round trip | 252.29 | 120.65 |
| 95th percentile round trip | 316.58 | 145.17 |
| App process CPU | 355.18 | 220.77 |

Round trips include the local automation socket and JSON. App CPU
includes other threads and background activity inside the app process.
This deliberately repeats a rare decision to make its cost measurable.
The comparison does not measure battery life, web page rendering or
Speedometer.

In a separate pressure run, the browser discarded zero eligible test
pages at warning level or within the grace period. At critical pressure
all 12 old pages slept, the 192 restored pages stayed asleep, and the
foreground page and WebKit draft survived. Three terminal backing pages
were released. All four original jobs continued writing after reselection.
The independent 16-terminal check saw zero restarts.
