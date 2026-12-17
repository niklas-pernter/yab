# Yab Phantom

See [the per-window Rust core](phantom-core.md) for the architecture,
[session restoration](phantom-sessions.md) for large workspace startup,
[tab and terminal measurements](phantom-transitions.md) for the switcher and parser,
[the browser measurements](phantom-scheduling.md) for the
120-tab workload and [the earlier WebKit assessment](phantom-webkit.md)
for historical Speedometer 3.1 scores.

Phantom is a private development build for this Mac. Build it from the
repository root with a full Xcode installation selected and stable Rust
with Cargo available. The builder also recognizes a repo-local rustup
installation in `.build/phantom-toolchain/{cargo,rustup}`.

```sh
./build.sh phantom
open "build/Yab Phantom.app"
```

The app uses system WebKit only. It is ad hoc signed with Hardened
Runtime and has no update feed. It uses the existing development artwork.
A normal `./build.sh` still builds Yab Dev.
An installed copy in `~/Applications` stays at its current version until
you replace it. Rebuilding only changes the copy in `build`.

| | Phantom | Yab Dev |
| --- | --- | --- |
| App | `build/Yab Phantom.app` | `build/yab Dev.app` |
| Bundle ID | `com.niklaspernter.phantom.dev` | `dev.serafim.fast.dev` |
| Application Support folder and keychain label | `Yab Phantom` | `Yab Dev` |
| Optional command | `yab-phantom` | `yab-dev` |
| Optional agent server | `yab-phantom-browser` | `yab-dev-browser` |

Phantom starts with an empty profile. It uses the regular agent permission
defaults and checks who connects to the automation socket. Integrations
are optional.

## What changes

- Native terminal tabs use the [Rust VT parser](phantom-terminal.md) with
  SwiftTerm 1.99.6. The package pins are in
  `Package.resolved`. Opening a terminal starts a shell under your macOS
  user account. Ordinary terminal tabs in the Phantom bundle use a
  [Rust helper](phantom-terminal.md) that keeps jobs running across browser
  restarts for up to 24 hours without a connection. Close the tab or delete
  its workspace to end the job. Private terminals end with the browser.
- The [Rust workspace code](phantom-rows.md) plans tab moves, bulk
  closes, nested folder disclosure, split repair, terminal status and
  workspace transfers. Closing a Terminal workspace selects the workspace
  immediately to its left. Closing the first returns to Terminal. A confirmed
  deletion still ends the shells belonging to the deleted workspace.

- The [Rust tab core](phantom-tabs.md) handles tab lookup, keyboard
  navigation, selection after closing, sleep priority and preview budgets.
- WebKit can throttle idle tabs detached from the window. Agent tabs and
  sites marked to stay awake keep their normal scheduling. Energy Saver
  and explicit benchmark overrides still take precedence.
- A hidden WebKit tab waits until it has a window to sample its page
  colors. A burst of hidden changes needs one pending refresh.
- WebKit feature flags are indexed once. Each tab still gets its own
  preferences. With dark pages enabled, the browser starts parsing the
  site list in the background with the other dark page rules.
- The browser checks the process count before asking WebKit for each
  process's tabs. The threshold and the rules for site isolation, media
  and private tabs are unchanged.

## Local comparison

Run from the repository root after compilation finishes. Each test opens
a new disposable profile. Keep the window visible. The full workday test
uses ffmpeg with libx264 to generate a silent 1080p60 clip.

```sh
python3 -B evals/phantom/verify.py "build/Yab Phantom.app"
python3 -B evals/phantom/terminals.py "build/Yab Phantom.app"
python3 -B evals/phantom/terminal-reconnect.py "build/Yab Phantom.app"
python3 -B evals/phantom/tabs.py "build/Yab Phantom.app"
python3 -B evals/phantom/lifecycle.py "build/Yab Phantom.app"
python3 -B evals/phantom/render.py "build/Yab Phantom.app" --restored 96
python3 -B evals/phantom/workday.py "build/Yab Phantom.app"
```

The terminal test starts 16 SwiftTerm sessions with local test jobs in a
disposable profile. It checks that web tab activity leaves those same jobs
running and closing two terminals leaves exactly 14 jobs reporting output.

The workday test opens 24 heavy loopback pages and eight simulated
coding sessions. Each session appends text to a bounded log in WebKit.
The test checks that each log advances while hidden, scrolls a local feed,
plays the video and times foreground opens. Use `--stress` for 96 heavy
pages and 16 coding sessions. Use `--opening-only` for the initial burst
alone. That option needs no video encoder.

The local pages exercise the browser without connecting to an account,
opening a shell, running a paid agent or sending prompts. Workday timing
does not measure the performance of an external coding tool, social
network or streaming service.
