# Terminal input in Yab Phantom

The [SwiftTerm overlay](../scripts/phantom-terminal.py) replaces the
transition table, parser loop and parameter storage in Phantom. It keeps
the terminal delegate and event observers. Other Yab builds
still use the pinned SwiftTerm sources as shipped.

## Keeping a job across a restart

Opening an ordinary local terminal in the Phantom app starts a
[Rust service](../Rust/PhantomTabs/src/shell/service.rs) for that tab.
It owns the pseudoterminal (PTY) and runs the login shell with the usual
terminal environment. The helper receives only its listening socket
and standard output and error connected to the null device. Browser
profile locks and other tabs' handles stay with the browser.

The [client](../Rust/PhantomTabs/src/shell.rs) uses a Unix socket inside
a user-owned directory with mode 0700. Both ends check the peer's user
ID. The endpoint is derived from the Phantom profile name and local tab
UUID. It is local to the macOS account. Processes running as that user
share this trust boundary. Only one browser connection can own the view
at a time. The service passes a duplicate master descriptor to the
[SwiftTerm adapter](../scripts/phantom/Shell.swift) for keyboard input,
terminal size, paste checks and foreground job detection. The service
alone reads the PTY. Its output goes through the existing parser thread.

Quitting or losing the browser detaches the view. The service continues
draining output for up to 24 hours after detach. Reloading the saved row
reconnects the tab and resumes job and status updates. Explicit tab close,
workspace deletion and shell exit end the session. There is no login
item. A reboot, a lost helper or expiry ends the live session. A shell
started by an older build cannot transfer to the helper. Private tabs,
automation tabs, shared pins and builds without the helper still use
the browser-owned SwiftTerm process.

The [replay buffer](../Rust/PhantomTabs/src/shell/replay.rs) keeps up to
2 MiB of recent display data per job in memory. It retains text, colors,
cursor edits, window titles and OSC 7501 status records. It filters old
clipboard operations, bells, graphics and device queries. Replay is a
bounded reconstruction. A full-screen program may need to redraw, and
older scrollback can be lost. Nothing re-executes a command from history.

On reattachment, new helpers report the replay byte count before handing
over the terminal descriptor. SwiftTerm draws that prefix while the
[pull request observer](phantom-reports.md#pull-requests-in-terminal-workspaces)
skips it. This also skips links printed while detached. Older helpers
can still reconnect through the original protocol, which lacks this
boundary and can present old text to the observer.

The [reconnect check](../evals/phantom/terminal-reconnect.py) launches
two synthetic foreground jobs in a disposable profile. It checks process
and tab identities across normal quit and forced browser exit, status
updates written while disconnected, then tab and workspace deletion.

On this Mac, build 202612171049 saved neither of the two terminal tabs
and both jobs exited on quit. Build 202612171355 restored both tab IDs
and both original foreground PIDs after each restart. Its two jobs
reported approval requests during the first disconnect and completion
during the second. Closing one tab left the other job alive. Deleting
the workspace ended that job and released its socket. Neither close
started a replacement shell.

## From the shell to the screen

1. Each terminal owns a [Rust parser](../Rust/PhantomTabs/src/parser.rs).
   The [bridge](../scripts/phantom/Parser.swift) lends it a read from the
   shell. Rust identifies up to 32 consecutive text rows or one command.
   Print and device control string (DCS) runs refer to the current input.
2. Completed CSI commands use the existing decoder. If a command spans
   reads, the state machine keeps its parameters, separators and prefix.
   A command can have 24 parameters, each capped at 65,535. An overlong
   parameter list suppresses dispatch. An overlong DCS header also
   disconnects any preceding handler.
3. Swift calls the terminal handler before asking for another event.
   The handler borrows the Rust parameter slots synchronously. Observer
   payloads and DCS handlers get owned Swift bytes. A synchronous callback
   feeding new input uses a separate parser. A reset invalidates the outer
   stream when it returns, including any outstanding DCS handler.
4. [Rust](../Rust/PhantomTabs/src/rendition.rs) interprets SGR parameters
   for styles, palette colors, RGB and underline variants. It distinguishes
   a colon chain with an optional color space from independent commands
   separated by semicolons. The [Rust arena](../Rust/PhantomTabs/src/arena.rs)
   assigns an ID to each distinct attribute. Swift keeps its native colors
   in ID order for drawing. The [row writer](../Rust/PhantomTabs/src/styled_row.rs)
   can commit a sequence of cached styles and mixed-width Unicode text
   together. A run that wraps, joins a cluster or ends in a partial scalar
   stays with the streaming decoder.
5. [Cursor motion](../Rust/PhantomTabs/src/motion.rs) uses the current
   screen dimensions, margins, scroll region and origin mode. Reverse
   wrapping queries the host for a wrapped row only when needed. Extended
   reverse wrapping skips complete cycles through the scroll region.
   Tabulation walks the stop flags once. The host applies cursor setters
   to preserve dirty rows and pending wrap behavior.
6. [Screen movement](phantom-grid.md#screen-movement) uses the same bounds
   for line feeds and index commands. Rust computes the scrolling region,
   moves full or partial rows and erases unprotected cells.

## Batching terminal output

While the parser is in its ground state, Rust finds the length of each
printable span, the length of its ASCII prefix and any trailing LF or
CR/LF. It scans plain text once. A lone carriage return still executes
immediately, including at the end of a read. A command stops the batch
before any observer or mode change can affect later text.

The [output bridge](../scripts/phantom/Output.swift) borrows these
descriptors from the parser. It checks which screen is active, passes
the ASCII prefix to the printer and applies each line advance in order.
An incomplete UTF-8 sequence and an active alternate character set still
use the existing decoding paths. Rust accounts for a carriage return
before checking whether the cursor is inside the scrolling margins.
SwiftTerm continues to update the scrollback and shell prompt marks.

At the bottom of a full-width screen, Rust batches complete CRLF rows.
Plain ASCII uses the parser's descriptors directly. For colored and Unicode
logs, the [line composer](../Rust/PhantomTabs/src/output.rs) stages up to
32 rows of at most 512 columns in the terminal's live arena. It carries
cached styles across line breaks and only publishes the style at the last
accepted break. Partial lines stay with the parser. Render snapshots never
copy this scratch space.

Swift installs or recycles the native line objects, then Rust writes the
cells together. The batch ends before any borrowed row could be recycled
again. Selection, scrollback reading, prompt marks that
need stamping, images, links and special input modes retain the individual
line path. Scroll notifications are delivered after parsing.

The [redraw handler](../Rust/PhantomTabs/src/erase.rs) can combine cursor
positioning, a line erase and several colored text spans in one row edit.
It uses the same composer to validate character widths before erasing.
Incomplete scalars, possible grapheme joins and wraps stay with SwiftTerm.
An unsupported escape ends the edit before that command.
Frame preparation compares a rewritten row with its
snapshot using the same arena, metadata and packed cells. A standalone
line with identical contents keeps its revision. A change in wrapping
restores paragraph-wide layout checks, including offscreen neighbors.

For colored output, the [style planner](../Rust/PhantomTabs/src/styled.rs)
looks ahead through up to 32 consecutive SGR commands and their text.
It resolves existing style IDs in the live arena. A new style, a changed
background or a different control returns to ordinary dispatch. For styled
text that fits on one line, the [row writer](../Rust/PhantomTabs/src/styled_row.rs)
commits several cached styles during one exclusive borrow. It preserves
wide character boundaries and counts each nonempty write. A wrap, an
image, a hyperlink or a partial scalar uses the regular printer. The
[host](../scripts/phantom/Styles.swift) advances only past committed runs.
If a callback changes the style or replaces the arena, parsing resumes
at the first unconsumed byte.

## Partial strings

The [string parser](../Rust/PhantomTabs/src/parser/body.rs) keeps partial
OSC and APC payloads in memory across reads. The ordinary string limit is
65 MiB. The smaller OSC 7501 and 7577 limits are 4,092 and 8,197 bytes
including their five-byte prefixes. Rust checks those prefixes before
growing storage for the incoming run. A dropped strict command retains
up to four tail bytes to distinguish UTF-8 from a C1 terminator. A strict
command ending in ESC waits for a backslash, even across reads. If another
command follows instead, its first byte is processed again in escape state.

The terminal releases completed string storage larger than 1 MiB. The
[agent status index](phantom-reports.md) is separate. Input stays local
to the terminal. No new service, timer or disk log is involved.

## Compatibility

After building the ordinary Swift test products and Phantom, run
`bash evals/phantom/terminal-buffer.sh`. The fixture compares screen contents,
cursor positions, attributes, device replies and agent records. It uses
release logging for the deliberately malformed CSI examples because
the debug parser diagnostics differ. It exercises 521 command splits,
nested OSC callbacks, interrupted resume commands, scroll margins,
reverse wrap, tab stops, 2,048 lines of scrollback, resize and both screens.

For Phantom build 202612171450 the replay output matched the ordinary
build byte for byte. It covered 138 output cases, 1,152 scroll checks,
16 status reports, 274 status checkpoints, 554 grid checks, eight resizes,
28 character edit frames and 96 screen snapshots. The fixture uses
synthetic terminal input. The [earlier CPU comparison](phantom-grid.md#output-batching-on-december-16-2026)
predates the colored scrollback and redraw changes.

SwiftTerm still invokes commands, processes keyboard and mouse input,
delivers scroll notifications, tracks prompt marks, segments combined characters,
handles images and draws the terminal. [Row storage and edits](phantom-grid.md)
use the same packed layout as the ordinary SwiftTerm build.
