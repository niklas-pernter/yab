# Agent status in Yab Phantom

The [Phantom overlay](../scripts/phantom-terminal.py) uses the same pinned
SwiftTerm sources as regular Yab. Only Phantom substitutes the
[record store](../scripts/phantom/TerminalProgramStatusStore.swift).
The PTY, shell process and view continue to belong to the tab.

## From an agent report to the tab row

1. SwiftTerm collects a complete OSC 7501 message. The existing
   [Rust parser](../Rust/PhantomTabs/src/vt.rs) validates the record ID
   and decodes the fields. SwiftTerm constructs the public value.
2. One [Rust index](../Rust/PhantomTabs/src/status.rs) per terminal tracks
   validated record IDs, update order, each record's state and
   whether it supplies a program name. Rust retains no titles, messages,
   command lines or terminal output buffers. The index is freed with its
   store and uses the existing terminal lock.
3. A replacement moves its ID to the end. Adding a new ID at the limit
   evicts the oldest of 256 records. A change to a named parent can change
   the effective app of a record that was reported earlier. Rust returns
   removal positions and the affected records' nearest named ancestors.
   The Swift bridge applies those edits to a copy-on-write array and
   publishes the full ordered snapshot. A reader of an earlier snapshot
   keeps its original values. Rust tracks the highest-priority record,
   breaking ties in publication order. The view publishes its index and
   the array under the same lock. If a newer snapshot has overtaken a
   queued event, the tab ranks the event's own records.
4. Clearing a path removes it and its descendants at component boundaries.
   Clearing `job/1` leaves `job/10` intact. On process exit only working and
   blocked records are removed. Completed children can fall back to a
   surviving ancestor's app name.
5. The browser still samples foreground process transitions on title and
   status events and uses one shared fallback timer. Rust determines
   whether a completion can be unseen. Only then does the host check
   window visibility. Owner lookup uses each browser's existing tab index.
   Swift retains key window, split visibility and activation decisions.
   [Rust](../Rust/PhantomTabs/src/watch_updates.rs) compares the sampled
   folder bytes before Swift decodes a new path. Progress messages still
   publish when a tab's title and status stay the same. A change of title
   owner or a pending completion triggers a fresh display check.
6. The Rust title filter removes controls, invisible formatting and leading
   spinner symbols. For non-ASCII characters it asks Swift for the Unicode
   category, keeping the host's definitions. A change to progress or a
   message alone no longer invalidates the cached text of the status title.

## Tracking a foreground job

Each terminal has one [Rust watch](../Rust/PhantomTabs/src/terminals/watch.rs)
with a timestamp, shell ID, foreground group and one retry flag. Title
and status events can sample the PTY immediately. A timer tick within
250 ms reuses the last result. If a new job's arguments were unavailable,
the next tick can retry once. A failed group query leaves the previous
job in place until a successful sample.

Swift queries Darwin on a foreground change. Rust compacts the argument
basenames into the same temporary buffer. It counts empty arguments
and stops after the declared argument count, before the environment.
The executable can identify Codex, Claude Code, Antigravity (`agy`) or
Gemini. A recognized launcher such as Node or Bash can identify the agent
through its first script argument. A filename passed to `cat` cannot.
The host decodes the returned prefix once.
At the prompt, the tab shows the shell's current directory again.
Working, blocked and completed states depend on the program sending
status reports. Recognizing its executable alone supplies no such state.

## Pull requests in Terminal workspaces

While an agent is in front, a GitHub pull request URL in live output
creates a Kept tab in the terminal's own workspace. For example,
`https://github.com/example/project/pull/42/files` creates the sleeping
row `example/project #42`. It stays above the divider until you remove it.
The terminal keeps focus, including when its workspace is parked.

The [Rust scanner](../Rust/PhantomTabs/src/terminals/pulls.rs) accepts
complete HTTPS links on github.com in ordinary text or OSC 8 hyperlinks.
It discards subpages, queries and fragments. The [browser](../Sources/Fast/PhantomPulls.swift)
checks the foreground job again, skips private and automation terminals,
and reuses matching tabs by home or current URL. Existing folders and
split pairs stay together. Only the first 16 distinct links per foreground
job are considered, so a redraw cannot keep adding tabs.

Detection uses the link itself. It does not run Git, fetch a branch's
PRs or check whether GitHub considers a linked PR open. A linked
historical PR can be kept too. The page loads when selected.

## Reproduce

Use the [Phantom build setup](phantom-core.md#reproduce) in a macOS login
session. Run the regular tests and optimized tests before comparing the
two SwiftTerm objects. The replay scripts use only generated input.

```sh
swift test --no-parallel --filter 'PhantomTests|PhantomReportTests|PhantomWindowIndexTests|AgentDockStopTests'
YAB_REPORT_BENCH=1 scripts/phantom-rust test --scratch-path .build/dev-optimized -Xswiftc -O --no-parallel --filter 'PhantomTests|PhantomReportTests|PhantomWindowIndexTests|AgentDockStopTests'
./build.sh phantom
python3 -B evals/phantom/terminals.py "build/Yab Phantom.app" --commands
bash evals/phantom/terminal-buffer.sh
bash evals/phantom/terminal-compare.sh
python3 -B evals/phantom/agent-status.py "build/Yab Phantom.app"
python3 -B evals/phantom/terminals.py "build/Yab Phantom.app"
```

The [replay](../evals/phantom/terminal-buffer.swift) captured 283 cursor
and style frames, the original 16 reports and 274 status checkpoints.
It also covered split reads, scrollback rollover, resizing, clearing and
the alternate screen. Unmodified SwiftTerm, the previous Rust parser with
Swift storage and the new index produced identical output. A Rust test
also compares each of 3,200 incremental updates and clears with a complete
reconstruction of the record hierarchy.

## Measurements

The [status replay](../evals/phantom/terminal-compare.sh) builds the same
SwiftTerm revision twice with whole-module optimization. Both use Rust for
scanning, scrolling and parsing. One keeps the previous Swift record store.
Each replay feeds 4 KiB chunks and retains the latest delegate snapshot.
The table shows the two runs per variant in milliseconds. Each run is
the median of nine timed repetitions after a warmup. The order was
previous, new, new, previous.

| Work for 4,096 reports | Swift store | Rust index |
| --- | ---: | ---: |
| One root record | 1.158, 1.229 | 1.034, 1.040 |
| 16 IDs carrying their own app names | 5.402, 5.585 | 2.048, 2.097 |
| 64 nested IDs inheriting a changing root name | 54.112, 56.309 | 4.029, 4.150 |

The optimized browser tests compared five batches with alternating run
order after a warmup. Median time to clean 32,768 synthetic titles went
from 37.753 to 2.787 ms. For 8,192 ownership queries across two windows
of 256 tabs each, scanning the rows took 52.341 ms and looking up the ID
in the warm index took 0.810 ms. Queries included misses, matches at the
end of each window and an earlier match. These operation timings exclude
view drawing, shell startup and disk I/O.

### Signed app

The [live check](../evals/phantom/agent-status.py) used the signed app
from `5cbfb33` and this change. Each run launched 16 local jobs in real
pseudo-terminals and put a local page in front. Each job wrote a spinner
title and a batch of progress reports ten times per second for eight
seconds. The heavier workload used 16 child IDs per job and the lighter one used
one (`--branches 1`). There were three runs per build with 16 child IDs.
With one child ID, a high wakeup count prompted two extra runs per build.
All five runs per build are included for that workload. Run order
alternated within pairs, starting with the previous build for the heavier
workload and the new build for the lighter one.

The probe verified each job's identity and row title, a blocked child's
priority, the workspace request count, completion after clearing a subtree
and title restoration after clearing the root. CPU time and wakeups came
from the app process, from the start signal through confirmation that all
16 blocked titles appeared. The child jobs' own CPU time is excluded.

| Child tasks per terminal | App measure | Previous median | Phantom median |
| --- | --- | ---: | ---: |
| 16 | CPU time | 1,701 ms | 1,350 ms |
| 16 | Wakeups | 582 | 575 |
| 1 | CPU time | 1,321 ms | 1,258 ms |
| 1 | Wakeups | 584 | 571 |

With 20,480 progress reports, CPU time was 20.6% lower by median. The
previous range was 1,670 to 1,890 ms and the new range was 1,312 to
1,385 ms. With 1,280 reports the 4.8% median difference was smaller
than the variation across runs. One light Phantom run recorded 1,645
wakeups. The other four recorded 556 to 579, compared with 572 to 679
for the previous build. The cause of the spike is unknown.

All 16 trials passed the state and job identity checks. The separate
[workspace test](../evals/phantom/terminals.py) preserved the split
and all 16 jobs through a 96-tab close. After two terminals closed, the
remaining 14 original jobs continued updating. These local tests use
generated shell output. They cannot establish a speedup for real model
inference or a gain in battery life.
