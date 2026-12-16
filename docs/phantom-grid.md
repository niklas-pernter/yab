# Terminal printing and scrollback in Yab Phantom

The [compiler overlay](../scripts/phantom-terminal.py) applies the
[Swift bridge](../scripts/phantom/Grid.swift) to the pinned SwiftTerm
sources for Phantom. The original dependency checkout stays unchanged.
A change to the packed layout, Unicode tables, break rules or affected
SwiftTerm source files must be reviewed before their hashes are updated.

## Following a print run

1. The [Rust parser](phantom-terminal.md) separates text from control sequences.
   ASCII text can go directly into an initialized row. For mixed text,
   [Rust](../Rust/PhantomTabs/src/grid.rs) reads bytes from the current
   buffer and up to three pending bytes from the preceding read. A split
   scalar needs at most four bytes of temporary storage.
2. Rust copies SwiftTerm's pinned Unicode lookup tables once per process.
   It checks UTF-8, width and grapheme boundaries before emitting a run
   of up to 256 scalars in a 512-cell scratch buffer. Each wide character
   has a head and a trailing spacer. The host supplies the style,
   hyperlink and OSC 133 semantic fields from the active terminal.
3. A possible join, invalid sequence or incomplete character ends the
   run before that input is consumed. SwiftTerm handles the remaining
   character, including combinations that require Swift's segmentation
   rules. Protected writes, insert mode and character set substitutions
   keep their existing behavior.
4. SwiftTerm applies cursor margins, wrap mode, image invalidation and
   scrolling callbacks. Rust writes only whole glyphs to a row and repairs
   the other half of any overwritten wide character. A short write with
   wrap disabled resumes the scalar path at the first unconsumed byte.
5. During resize Rust scans trailing cells, treating colored blanks as
   empty. It resolves combined characters in the terminal's own arena,
   then computes new row lengths across borrowed slices. A wide glyph
   moves to the next row if it would straddle the right margin.

## Resizing a terminal

The [Rust layout code](../Rust/PhantomTabs/src/reflow.rs) decides how
many rows to pull from history, append, remove and trim. It tracks
the live screen, the cursor and saved cursor, and the row the user
is reading. The [adapter](../scripts/phantom/Resize.swift) keeps
SwiftTerm's cell copies so prompt marks travel with their text.

On a wider screen, surviving rows move toward the beginning of the
ring in one forward pass. On a narrower screen, the adapter gathers
each wrapped paragraph in order. Rust places the new rows from the
bottom up and clips the oldest rows to the scrollback limit. Swift
holds only the surviving row references during the move. The scratch
list no longer reserves space for the full history capacity.

The active program redraws its own cursor paragraph. For the remaining
paragraphs, Rust assigns soft wrap boundaries in order so link lookup
does not join two sides of a text gap.

## Row storage and snapshots

The [Swift adapter](../scripts/phantom/Cells.swift) gives each storage
page one [Rust allocation](../Rust/PhantomTabs/src/cells.rs) of packed
64-bit cells. Resizing copies the retained prefix into a fresh page.
The allocation stays at a fixed address until its owner releases it.
Pages with the same encoding can copy overlapping ranges directly.
A transfer between different terminals decodes and repacks the cells
because the same identifier can describe different colors or text.

Character insertion and deletion repair wide glyphs at the cursor,
shift boundary and right margin. Rust returns the repair count so Swift
can update the same generation counters and prompt marks as SwiftTerm.

Each [arena](../Rust/PhantomTabs/src/arena.rs) assigns stable style and
grapheme IDs. A render snapshot shares immutable scalar sequences and
holds an independent prefix of native attributes. Refresh accepts only
new entries from that same terminal while the caller holds its lock.
Releasing the live terminal leaves existing snapshots readable. Only the
Unicode tables are global.

On a scroll, [Rust](../Rust/PhantomTabs/src/snapshot_scroll.rs) checks
the viewport offset, scrollback trim count, line identity and generation.
Matching rows can reuse their packed cells and decoded text. Revision
counters stay at their screen positions. SwiftTerm refreshes bidirectional
layout, images and search after a move. Changing buffers, resizing or
replacing the arena bypasses this reuse.

## Screen movement

For line feed, index and reverse index, the
[Rust screen code](../Rust/PhantomTabs/src/screen.rs) checks the cursor
against both margins and the scroll region. The
[Swift adapter](../scripts/phantom/Screen.swift) applies the move and
notifies observers for each row that enters scrollback.

The [scroll planner](../Rust/PhantomTabs/src/scroll.rs) chooses when to
append a line, recycle the oldest one or shift a pane in place. When a
terminal keeps a fixed footer below the output, Rust inserts the blank
row directly above it by rotating the footer and the new slot together.
The [bridge](../scripts/phantom/Scroll.swift) marks the moved range once.
If the user is reading history, evicting the oldest line moves the
viewport back one position so the same text stays visible.

For a line feed at the bottom of a full screen, Rust handles cursor
advance and ring placement in one call. A selection, graphics placement,
horizontal margins or a reader looking at older output requires the
general path. SwiftTerm applies the prompt metadata and notifies the
view after each scroll.

During hyperlink cleanup, the bridge lends up to 128 live storage
descriptors at a time from the normal and alternate buffers. Rust marks
16-bit payload codes directly from packed cells in a shared bitmap.
SwiftTerm keeps the current link alive and releases unreferenced codes.
The scan avoids a copy of every slot in each ring.

Inserting or deleting several lines rotates the affected part of the
row ring once, even when it wraps through slot zero. Rust permutes
borrowed references without retaining them. Swift replaces the vacated
rows and adjusts selections, images and bidirectional layout.

For narrow margins, Rust copies each affected cell range once. Rows with
shell prompt marks or hard continuation groups use SwiftTerm's stepwise
copy so intermediate mark collisions still resolve in order. Selective
erase skips protected cells and repairs wide glyphs at the boundaries.

## Erasing and redrawing

A terminal program can repaint a progress line by moving the cursor
and clearing a span. [Rust](../Rust/PhantomTabs/src/erase.rs) handles
the range, repairs both edges of wide characters and writes the fill
in one call for EL and ECH. Selective erases skip protected runs.
ECH always breaks the wrap into the next line, even if every cell was
protected. Display erase lends up to 64 rows per call under the
terminal lock. The [adapter](../scripts/phantom/Erase.swift) applies
the returned changes to wrap, image, bidirectional and line generation
metadata in the original order.

Rectangular copies previously collected a temporary array of cells
for each source row. Rust clips the rectangle and chooses the copy
direction. Moving down over the source copies bottom up. Each row uses
an overlap-safe move in the same arena. A selective rectangular erase
keeps style, link and prompt fields. A row with a background color
that needs a native style ID goes through SwiftTerm's conversion.

## Preparing text for display and copy

The [row reader](../Rust/PhantomTabs/src/cell_text.rs) borrows the packed
storage of one frame at a time. It groups adjacent single-column ASCII
and blank cells by style and link state. Selection, search and link hover
ranges can split a group even when the text style stays the same.
SwiftTerm applies its native attributes to each run and maps UTF-16
positions back to the terminal columns. The Metal path can use the same
bytes and boundaries for plain rows. The native renderer still handles
wide cells, combining marks, graphics, bidirectional layout and custom
font fallback.

A terminal cell can span several UTF-16 units. Plain text needs no
lookup table. For mixed text, [Rust](../Rust/PhantomTabs/src/cell_ordinals.rs)
stores a mask of continuation units and a count of preceding cells per
64 units. SwiftTerm maps a glyph back to its cell with a population
count, including when a grapheme crosses a block boundary.

Copy and search use a separate UTF-8 encoder over the live row. It can
keep nulls for raw output or replace them with spaces for display. The
encoder trims the right edge and skips wide continuations only when
requested. A long grapheme can require a second pass at the exact byte
count. Custom character and text providers still receive each cell.

## Verification

Use the [Phantom build setup](phantom-core.md#reproduce). Build the
regular test object and optimized Phantom object before comparing them.

```sh
swift test --no-parallel --filter 'AgentDockStopTests|FieldCommandLeadTests'
scripts/phantom-rust test --scratch-path .build/dev-optimized -Xswiftc -O --no-parallel --filter 'PhantomTests|PhantomReportTests|AgentDockStopTests'
./build.sh phantom
bash evals/phantom/terminal-buffer.sh
bash evals/phantom/terminal-compare.sh --grid
bash evals/phantom/terminal-compare.sh --screen
bash evals/phantom/terminal-compare.sh --erase
bash evals/phantom/terminal-compare.sh --scroll
bash evals/phantom/terminal-compare.sh --resize
bash evals/phantom/terminal-compare.sh --paint
python3 -B evals/phantom/terminals.py "build/Yab Phantom.app"
python3 -B evals/phantom/agent-status.py "build/Yab Phantom.app" --grid mixed --ticks 32 --branches 1
```

The [replay](../evals/phantom/terminal-buffer.swift) compares text,
cursor positions, widths, styles, protection, hyperlinks, semantic roles
and status records. Its 554 grid snapshots include every cut in each
test sequence. It also captures 521 cursor and style frames, 16 report
cases, 274 status checkpoints and eight resizes of long wrapped output.
Another 42 viewport checks resize both dimensions with history limits of
zero, nine and 50,000 rows. They compare cursor and saved cursor positions,
scroll position, prompt mark counts and text before and after cursor restore.
A further 28 frames cover character insertion and deletion inside margins,
wide glyphs and resizes after hundreds of different styles and clusters.
Another 96 screen snapshots exercise wrapped scrollback, the alternate
screen, large shifts, narrow margins, protected cells and shell marks.
Another 96 erase and rectangle cases cover protected runs, overlapping
copies, edge wraps and dirty ranges on screens of five and 71 rows.
The 1,152 scroll frames compare retained text, trim counts, viewport
positions and both redraw ranges with and without a fixed footer.
The hyperlink check verifies 165 links in history after collecting
payloads on both screens.
The 48 [output cases](phantom-terminal.md#batching-terminal-output)
repeat eight streams at six chunk sizes. They include consecutive empty
lines, a full batch followed by a mode change, margins, hyperlinks,
prompt marks and an alternate character set.
The Rust tests cover every valid scalar and a truncated prefix, malformed
sequences, split input, packed fields, wide seams, partial writes and
reflow over empty and short rows.

## Preparing terminal rows on December 16, 2026

The [paint replay](../evals/phantom/terminal-paint.swift) compares the
same SwiftTerm revision with and without the Rust row reader. Both builds
use whole-module optimization and expose the internal drawing functions
to the fixture. The 739 records matched byte for byte. They include
UTF-16 offsets, font and color runs, search, selection, concealed text,
links, copied text and rows with emoji and combining marks.

Each sample prepares one 120-column row 500 times. The table gives
median thread CPU milliseconds after two warmups and 24 alternating
pairs. The last column uses the median of the paired ratios.

| Operation | Previous | Rust row reader | CPU reduction |
| --- | ---: | ---: | ---: |
| Attributed code | 8.946 | 1.947 | 77.6% |
| Attributed color and style | 13.543 | 7.270 | 45.8% |
| Attributed mixed writing and shapes | 18.419 | 13.362 | 28.7% |
| Plain Metal row with styles | 1.144 | 0.967 | 14.7% |
| Trimmed code text | 1.172 | 0.122 | 89.4% |

These figures cover preparing text from an existing snapshot. They exclude
the PTY, drawing pixels, GPU work, WebKit and end-to-end interaction time.

## Terminal redraws on December 16, 2026

The `--erase` comparison uses the pinned SwiftTerm screen methods
as its reference. Both executables use Phantom's Rust parser and packed
cell storage with the same Swift optimization flags. Each sample feeds
2,048 repetitions in 4 KB chunks to a 100 by 24 terminal. The harness
alternates which executable runs first and discards two warm-up pairs.
The paired change is the median of the 24 individual thread CPU ratios.

| Operation | Reference median | Phantom median | Paired CPU change | Faster pairs |
| --- | ---: | ---: | ---: | ---: |
| Rewrite a progress line and erase seven characters | 0.2462 ms | 0.2509 ms | +0.9% | 10 of 24 |
| Erase from row six to the bottom and print mixed text | 1.3567 ms | 1.1263 ms | -17.3% | 24 of 24 |
| Copy a 15 by 80 block down one row and right one column | 12.5081 ms | 0.6599 ms | -94.7% | 24 of 24 |

The first version kept a local reference to the cursor row. The
progress-line case took 2.9% more CPU in that run. The final version
borrows the ring slot for the edit, with the result close to even.
The largest savings apply to applications that issue rectangular
copies. The measurement excludes drawing, PTY I/O and WebKit.

Signed build `202612161305` produced the same 97,106 replay lines
as the regular SwiftTerm object. In two disposable workspaces, four
real shell jobs per run survived closing a neighboring workspace and
96 web tabs with zero restarts. Under simulated memory pressure all
four original jobs kept updating while three terminal backing pages
were released. The command-label probe timed out on one tab-list
request. It passed in isolation and after another workspace run,
including all three synthetic agent labels and the return to the
prompt. The cause of the timeout remains unknown.

## Continuous output on December 16, 2026

The `--scroll` comparison keeps the same pinned SwiftTerm revision,
Rust parser, grid, resize logic and optimization flags. The reference
uses Phantom's previous scroll path from `13f231d`. Each sample feeds
8,192 lines of code in 4 KB chunks to a 100 by 24 terminal with a
4,096-line history. The footer case holds the last six rows still.
Both optimized builds and the original SwiftTerm replay produced
identical output across 93,265 lines.

The first version planned every scroll separately from line feed. It
cost 9.0% more CPU time on continuous output. Combining both decisions
for ordinary full-screen output gave the following results. The replay
alternates sample order and discards two warmup pairs per case.

| Workload | Previous median thread CPU | New median thread CPU | Median paired reduction | Faster pairs |
| --- | ---: | ---: | ---: | ---: |
| Continuous output | 0.4449 ms | 0.3872 ms | 13.0% | 24 of 24 |
| Output above a fixed footer | 0.9858 ms | 0.8533 ms | 12.6% | 24 of 24 |

These measurements cover terminal input processing. They exclude shell
execution, display, browser navigation and battery use.

## Scrollback layout on December 16, 2026

The `--resize` comparison builds the same SwiftTerm revision twice
with whole-module optimization. Both versions use the Rust parser,
cell storage and wrap lengths. The reference uses the Swift resize
code from Phantom `47f0858`. Their full replay outputs matched byte
for byte, including the 42 viewport checks.

Each sample fills a 100-column terminal with 8,192 mixed text and code
records, retaining up to 4,096 rows of history. The timed section changes
the width to 67, 123, 47 and 101 columns. Two warmups precede 24 paired
samples with alternating order. The change is the median of the ratios
within each pair.

| Operation | Previous median | Rust layout median | Paired CPU change | Faster pairs |
| --- | ---: | ---: | ---: | ---: |
| Four width changes | 5.0716 ms | 4.5120 ms | -9.9% | 24 of 24 |

This measures terminal thread CPU time. It excludes feeding the input,
rendering the window, WebKit work and the program redrawing its prompt.

## Output batching on December 16, 2026

The [batched parser](phantom-terminal.md#batching-terminal-output)
recognizes 32 complete ASCII lines with CR/LF in one call when the lines
are in the same read. Previously the same input took 96 parser calls.
Each line still reaches the printer and scrollback separately.

The following comparison links the same fixture against the optimized
SwiftTerm object and matching Rust archive for each build. The baseline
is `d800a3f`. The candidate is build 202612161015. Both executables gave
byte-identical replay output, including the 48 new batch cases. As in
the screen edit comparison below, each sample feeds 2,048 records in
4 KiB chunks. Two warmups precede 24 alternating pairs. The percentage
is the median change in thread CPU time within a pair.

| Workload | Previous (ms) | Batched (ms) | Paired change | Faster pairs |
| --- | ---: | ---: | ---: | ---: |
| Print code with ordinary line feeds | 0.4690 | 0.3859 | -17.4% | 24 of 24 |
| Insert six lines and delete four | 3.4940 | 3.4120 | -0.8% | 14 of 24 |
| Scroll six rows up and four down between column margins | 5.6776 | 5.2674 | -7.4% | 21 of 24 |
| Erase a line while preserving protected text | 1.3521 | 1.3102 | -3.5% | 24 of 24 |

Ordinary output improved in every pair. The multi-line editing result
is close to even. The timings cover terminal input processing only.
To compare two saved fixture executables, run
`python3 -B evals/phantom/terminal-pairs.py BEFORE AFTER --screen`.

## Screen edits on December 16, 2026

The [paired replay](../evals/phantom/terminal-pairs.py) used the optimized
SwiftTerm objects and Rust archives from `e4f8033` and the new Phantom
build. Both ran the same fixture and returned identical replay output.
The new object imported five additional Rust screen functions. The
`--screen` command above reproduces the workloads using two freshly
compiled overlays with whole-module optimization.

Each sample feeds 2,048 records in 4 KiB chunks to a 100 by 24 terminal.
The clock measures CPU time on the feeding thread. The two processes
alternate which runs first. After two warmups, the table reports the
median time per build and the median percentage change across 24 pairs.

| Workload | Previous (ms) | New (ms) | Paired change | Faster pairs |
| --- | ---: | ---: | ---: | ---: |
| Print code with ordinary line feeds | 0.4790 | 0.4999 | +5.7% | 6 of 24 |
| Insert six lines and delete four | 16.0290 | 3.8367 | -76.2% | 24 of 24 |
| Scroll six rows up and four down between column margins | 38.4167 | 5.8290 | -84.7% | 24 of 24 |
| Erase a line while preserving protected text | 3.1952 | 1.5521 | -51.3% | 24 of 24 |

The regression on ordinary output amounts to about 0.021 ms per 2,048
lines by the difference in medians. The larger gains apply to repeated
screen edits. The replay excludes shell execution, rendering and WebKit.

## Print and resize costs on December 15, 2026

The baseline uses the Phantom overlay as of `01d53ce`, including Rust
CSI, status records and the circular list. Both replay executables use
the same SwiftTerm revision with whole-module optimization, the same
Rust archive and the same fixture. The script checks the imported
functions in each object. Both optimized builds produced byte-identical
replays. A separate comparison matched regular SwiftTerm in the app
builds. Debug builds log six additional diagnostics for malformed input.

Early wall-clock runs showed large changes between consecutive samples.
Short colored fragments took about 10% longer in the first version.
The revised implementation handles short writes separately and copies
consecutive ASCII within a mixed print run without repeating Unicode
checks. The [paired comparison](../evals/phantom/terminal-pairs.py) runs
two processes, alternating which executes each sample first. It measures
thread CPU time, excluding process startup, input preparation and output
verification. It discards two warmups per case, then keeps 24 pairs.
Each input has 8,192 lines and arrives in 4 KiB chunks. Only the four
width changes are timed in the resize case.

| Replay | Previous median ms | Rust grid median ms | Median change within pairs | Faster pairs |
| --- | ---: | ---: | ---: | ---: |
| ASCII code | 0.594 | 0.614 | +0.4% | 12/24 |
| Short colored output | 1.823 | 1.839 | +1.2% | 10/24 |
| Mixed code and Unicode | 3.729 | 2.806 | -24.4% | 24/24 |
| Wide characters | 3.126 | 3.053 | -3.3% | 19/24 |
| Combining marks and emoji | 63.117 | 61.915 | -3.4% | 17/24 |
| Scrollback resize | 9.620 | 9.072 | -5.2% | 20/24 |

The paired change uses the median of the 24 individual ratios, so it
can differ from the percentage computed from the two group medians.
The most consistent improvement was on lines mixing ASCII with Unicode,
such as progress bars and file names. Plain and short colored output
showed small increases. These timings cover terminal processing only.

## Live terminal sessions

The [agent test](../evals/phantom/agent-status.py) ran 16 local jobs
in separate terminal tabs with a local web page in front. Every job sent
128 colored lines plus a title and status update ten times per second for
32 ticks. Each launch therefore handled 65,536 lines and 512 progress
reports. The jobs then requested approval, finished and cleared their
status. The test checks that every job keeps its identity and restores
its title, and that the workspace clears its approval indicator.

A pilot with a two-second wait overlapped startup cleanup. The final
runs let the app settle for eight seconds, then measured from the shared
start signal through the first observation of all 16 approval requests.
For each workload the launch order was previous, current, current,
previous. The numbers below cover the main app process in each launch.
They include UI and scheduling work and exclude child shells and WebKit
processes. Wakeups sum package idle and interrupt wakeups.

| Output | Build | CPU ms | Wakeups | Final footprint in MiB |
| --- | --- | ---: | ---: | ---: |
| Mixed | `01d53ce` | 654, 649 | 272, 229 | 344.9, 341.9 |
| Mixed | Rust grid | 514, 403 | 198, 199 | 346.3, 348.5 |
| ASCII | `01d53ce` | 305, 304 | 212, 248 | 344.0, 345.6 |
| ASCII | Rust grid | 352, 345 | 253, 252 | 342.6, 342.1 |

In this short test, mean app CPU decreased by 29.6% for mixed output
and increased by 14.4% for ASCII. The change on ASCII was larger than
the difference in the replay. Both types of output use ANSI color codes
in the app test.

A second ASCII test used `--ticks 96` for 196,608 lines and 1,536
reports per launch, in the order current, previous, previous, current.

| Output | Build | CPU ms | Wakeups | Final footprint in MiB |
| --- | --- | ---: | ---: | ---: |
| ASCII | `01d53ce` | 969, 883 | 656, 794 | 341.2, 335.3 |
| ASCII | Rust grid | 828, 1078 | 571, 1015 | 339.3, 337.3 |

Mean CPU increased by 2.9% and mean wakeups by 9.4% on this longer
ASCII test. One pair improved and the other regressed. These small
samples leave ASCII performance uncertain. The mixed replay has the
strongest evidence of a CPU saving. The app measurements do not
establish an overall battery or memory improvement.

All twelve launches passed the status, title and job checks. In a
separate [workspace test](../evals/phantom/terminals.py) the split and
all 16 jobs survived moving workspaces and closing 96 web tabs. After
two terminals closed, the other 14 original jobs continued to update.
