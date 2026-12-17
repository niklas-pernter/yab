# Session restoration in Yab Phantom

## What runs on startup

Phantom reads the same JSON files as the other builds. Its
[Rust reader](../Rust/PhantomTabs/src/storage/decode.rs) parses one
complete session at a time. The [writer](../Rust/PhantomTabs/src/storage.rs)
handles plain tabs, folder paths, live sources, per-tab status, custom
marks, split positions and the active tab. It distinguishes omitted fields
from explicit false, empty strings and empty arrays. Dates on live marks
use Apple's reference date. The last visit time uses seconds since 1970.

The [Swift bridge](../Sources/Fast/PhantomStorage.swift) borrows the
decoded row only while constructing the application's value types.
Rust owns the buffers until the bridge releases them. Swift keeps the
existing file locations, serial disk queue and atomic replacement.

The [Rust save queue](../Rust/PhantomTabs/src/save_queue.rs) groups pending
requests by destination before encoding. Reads see the newest pending
row. The writer tries that row first and falls back to earlier rows in
the batch if it fails. Recovery copies, blocking writes and removal of
a space keep separate batches so writes cannot cross those operations.
An earlier batch finishing cannot retire a newer request for the same file.

The primary window checks if a tab switch needs an immediate save. The
[row comparison](../Rust/PhantomTabs/src/row_shape.rs) uses the order of
eligible tabs, their IDs, kept flags and pin labels. A shared invalidation
flag lets focus and title changes reuse the previous answer. Opening,
moving or closing a tab invalidates the row, as does a change to a pin,
kept flag or session eligibility. The ordinary delayed save still records
the active tab, titles, addresses and visit times.

Unknown fields, duplicate keys, unsupported representations and malformed
data go through the original whole-file Codable reader. This also covers
older encodings, explicit nulls and future enum values. If both readers
fail, Yab preserves the unreadable file using its existing quarantine
path. The Rust reader never returns a partially decoded row. The same
reader is used for space index recovery and local sync snapshots.

During a restore, Swift parses URLs and assigns a number to each folder
key using native string equality. The [Rust row planner](../Rust/PhantomTabs/src/restore_rows.rs)
checks Mail eligibility, pin and kept status, selection and folder
membership in saved order. It resolves duplicate ancestors and the depth
limit before Swift creates the folders. A folder can first appear as an
ancestor and later supply its own color, mark or live source. Split
partners still use their original saved positions.

Rust indexes a single snapshot of live IDs followed by eligible
candidates. The first available occurrence keeps its ID. A conflict, a
missing ID or an entry shared with another window gets a new local ID.
WebKit still creates and wakes pages in the appropriate profile.

## Saving a window

The [checkpoint planner](../Rust/PhantomTabs/src/checkpoint.rs) groups
visiting tabs by their home space in display order. A normal save writes
the current row and affected homes. A full save also includes every other
parked row once, then saves the shared pins separately. When no tabs are
visiting, the [bridge](../Sources/Fast/PhantomCheckpoint.swift) reuses the
window's tab array.

Rust decides when to clear a list key, create one for a second window
or mark the local copy as shared. Swift checks private browsing, agent
handoffs and URL eligibility before creating an entry. Rust maps the
selection and both halves of each split to the surviving entries.
For ordinary Phantom terminals, the local checkpoint stores the tab ID,
the canonical terminal URL and a fixed title alongside normal tab metadata.
It excludes private and automation terminals. The local row keeps a
terminal's identity even when the window shares its other tabs. Terminal
entries and splits involving them stay out of sync records.

The [terminal helper](phantom-terminal.md) keeps the live process. The
session file contains no terminal transcript or shell command. Once the
job is gone, opening a restored terminal starts a new login shell.

## Discovering session files

[Recovery](../Rust/PhantomTabs/src/recovery.rs) uses the same filename
rules for the first space, other spaces and additional windows. Rust
matches the basenames and sorts the candidates by name. Swift reads
them in that order and reserves an ID only once a usable row has been
decoded. A valid space list, even an empty one, takes precedence over
orphaned files. Deletion matches a window ID and the exact target space.
A backup with extra text in its name stays in place.

For imported profiles, Swift gives equivalent Unicode names the same
integer key. Rust respects existing sign-in links and chooses the first
owner for each remaining group. Access to the actual stores stays on
the Mac.

## Shared windows and recovery

The [row planner](../Rust/PhantomTabs/src/reconcile.rs) receives integer
keys assigned using Swift's Unicode string equality. It indexes shared
identities and homes, tracks where each surviving page lands and maps
split partners and the current selection to the new positions.

- A shared entry keeps the list's membership and folder metadata. Each
  window retains its own URL, title, visit count, depth and last visit.
- For older rows without shared IDs, a pin or kept entry can match its
  home address. Ordinary tabs at one URL remain separate when sharing
  is enabled.
- A shared pin selected in a space has a negative saved position. Folding
  and separating the row converts between the two coordinate systems.
- If a quit interrupted a move out of the shared pin file, the destination
  wins for metadata and competing splits. The copy must land on disk
  before the source is cleared.

### Changes while windows are open

The [live planner](../Rust/PhantomTabs/src/kept.rs) runs for the visible space
and for spaces parked in memory. Rust encodes the shared fields in row order
once per broadcast. A receiving window compares those bytes with its own
list. Navigation, page titles and visit statistics stay local. Unsupported
data uses the original per-entry comparison.

When the lists differ, Rust matches each shared ID to a local tab at most
once, orders the row and identifies any parked split that lost a member.
The [window bridge](../Sources/Fast/PhantomKept.swift) keeps existing tab
objects, applies folder metadata and creates missing copies. A page without
a shareable address stays local. A tab that owns a shell also stays local
while showing a web page. Back can still return to its terminal. Turning
off sharing for today's tabs detaches a local terminal even if the tab
previously mirrored a web page.

## Reproducing the checks

Run these commands on macOS from the checkout. The signed app probes
use fresh test profiles, generated JSON and local pages.

```sh
YAB_TAB_BENCH=1 scripts/phantom-rust test --scratch-path .build/dev-optimized -Xswiftc -O --no-parallel --filter 'PhantomCheckpointTests|PhantomSessionTests|PhantomKeptTests|TodayEveryWindowTests|PhantomRecoveryTests|SpaceRecoveryTests|SpaceLinkTests|SpacesKeptOnTests|WindowSessionsTests|SessionWriteQueueTests|KeptEverywhereTests|SharedPinsTests|SyncStaleReturnTests'
./build.sh phantom
python3 -B evals/phantom/verify.py "build/Yab Phantom.app"
python3 -B evals/phantom/sessions.py "build/Yab Phantom.app"
python3 -B evals/phantom/sessions.py "build/Yab Phantom.app" --recovery
```

The [compatibility tests](../Tests/FastTests/PhantomSessionTests.swift)
check the nested schema through both readers and writers, compare shared
rows with the original implementation under 88 combinations and check ID
reuse and suppression. Rust tests truncate a full row at every byte and
mutate each byte with eight different values. A successful parse must
survive encoding and another read.

The [full save test](../Tests/FastTests/PhantomCheckpointTests.swift)
uses two home spaces, three visiting web pages, a private visitor and
a parked split. On December 16, 2026, the original save path wrote all
three visiting pages on a normal save, then lost all three on the final
flush. Phantom build 202612161113 preserved all three in their original
spaces across both saves. The private visitor stayed out of both files
and the parked split kept its order and selection.

## Measurements on the development Mac

The in-process benchmark uses 512 kept tabs, all in nested folders, with
128 live-folder records and one split. It reverses the shared list for the
multi-window join. The two paths run in alternating order. Each sample
averages three calls. The table uses the median of three optimized runs,
each with nine samples after warmup. Times include the Swift bridge and
exclude file I/O. The encode and decode references use Foundation Codable.
The join reference uses the original Swift implementation.

| Operation | Reference median (ms) | Rust via Swift (ms) |
| --- | ---: | ---: |
| Decode | 2.396 | 0.333 |
| Encode | 2.166 | 0.280 |
| Restore shared and window-local state | 0.593 | 0.142 |

The [signed app check](../evals/phantom/sessions.py) opens 512 tabs with
128 kept tabs in eight groups under a parent folder. It checks both splits,
including their divider positions. The first launch wakes only the two
halves of the selected split. It selects another page, requests a normal
quit from macOS and checks the row written to disk. A second profile
launches those exact bytes. Only the new front page should wake.

The previous signed build at `76ff3a1` ran first and last. The new build
ran twice in between. Each pass started from a clean profile. The session
stage includes reading the file and building the tab objects. The window
mark is the time from process start until the app submits the first
window frame to the window server.

| Median duration (ms) | Previous signed app | Current signed app |
| --- | ---: | ---: |
| Session stage on generated data | 56.65 | 46.75 |
| Session stage on the saved copy | 57.20 | 47.10 |
| Session stage across all four launches | 57.00 | 46.90 |
| First window frame across all four launches | 725.05 | 710.95 |

All eight launches preserved the IDs, names, URLs, folders, split ratios,
selection and expected sleep state. The session stage took about 18% less
time in this sample. Two passes per build provide limited evidence about
total launch time. Earlier fixture setup runs during compilation were
excluded from the comparison.

The signed recovery check restored a valid row with an unrecognized field
and kept the original bytes of a truncated file. The separate terminal
workload kept all 16 jobs alive while closing 96 web tabs. After closing
two terminals, the 14 remaining jobs kept updating through a window
transfer with their split preserved. Shell jobs in this test are local
fixtures. Session restore keeps the existing eligibility rules for URLs
and does not restart terminal commands after a quit.
