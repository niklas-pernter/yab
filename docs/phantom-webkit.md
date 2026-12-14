# Yab Phantom on WebKit

This report is historical. See [the current results](phantom-scheduling.md)
for the Rust scheduler and preview cache.

## What was tested

This assessment covers the macOS Phantom build on an M5 Pro Mac with
48 GB of memory. The system reported macOS 27.3 and WebKit build
22626.1.12.11.4. Each run used a new test profile. Speedometer ran on
the official site. The other timed tests used a loopback HTTP server.
No personal tabs or real agent sessions were used for timing.

The installed build was 202612141601. Speedometer and tab switching
used candidate 202612141639. The final build, 202612141701, added
phishing warning safeguards. It was checked separately for loading,
cleanup, signing and WebKit selection. All three builds used WebKit.

The tests answer different questions.

- **Switching** measures the time from Yab receiving a tab selection to
  its WebKit presentation callback. A previously captured image can cover
  a wait. The callback is the point at which Yab starts revealing the live
  page. Physical display latency and mouse input latency are outside this
  interval.
- **Loading** measures from sending the open command through the page's
  load event. This includes the wait before each navigation starts.
- **Scrolling and playback** measure animation callbacks and decoded
  video frame counters in a visible local feed. Neither measures every
  frame that reached the physical display.

## BrowserBench Speedometer 3.1

The [official benchmark](https://browserbench.org/Speedometer3.1/)
measures responsiveness inside web applications. It does not time cold
startup, a burst of tabs or the browser's tab strip. The test clicked
the official Start Test button, kept the default workloads and read the
summary's score and uncertainty. Higher scores are better. There are
no changes to Yab based on the benchmark site.

The Mac was on AC power. Each trial used a new profile with one page
and the compiler idle. Existing personal applications stayed open.
The [test instructions](https://browserbench.org/Speedometer3.1/instructions.html)
recommend leaving the browser focused with other programs closed.
The runner samples page focus and visibility before the start and every
six seconds until the summary appears. Sampling can miss a brief change
between checks.

Windowed results at 1264 × 786 CSS pixels are diagnostic only. Each page
stayed visible at every sample, but each trial lost focus at least once.

| Trial | Build | Score | Samples without focus |
| --- | --- | ---: | ---: |
| 1 | Candidate | 53.0 ± 3.9 | 4 of 5 |
| 2 | Installed | 50.9 ± 3.3 | 3 of 5 |
| 3 | Candidate | 59.2 ± 5.2 | 1 of 5 |
| 4 | Candidate | 53.5 ± 3.8 | 4 of 5 |
| 5 | Installed | 54.3 ± 4.1 | 4 of 5 |

In a separate full-screen trial at 1496 × 895, the installed build scored
60.1 ± 5.6. The window stayed active, but the document lost focus in
two of five samples. The candidate's full-screen window went into the
background and made no progress. That attempt was stopped. One earlier
windowed attempt also lost focus before completion. No score is assigned
to incomplete attempts. The windowed medians were 52.6 installed and
53.5 on the candidate. These results cannot establish a Speedometer win.

## Tab switching

Each build launched twice with 24 locally generated pages.
One page was the starting point. Each of the other 23 was selected
once and then revisited, in the same order across runs. The four
completed runs alternated candidate and installed builds. An attempt
that opened with the test window hidden was discarded. Each run checked
the chosen engine and actual engine on all 24 pages. All were WebKit.

| Time from selection, ms | Installed | Candidate |
| --- | ---: | ---: |
| Median to start showing the destination | 19.07 | 1.33 |
| Median to reveal a first visit | 38.72 | 39.28 |
| Median to reveal a revisit | 37.70 | 30.04 |
| Median to reveal across all 92 switches per build | 37.88 | 36.97 |
| 95th percentile to reveal | 82.92 | 49.35 |
| Maximum to reveal | 114.14 | 107.00 |

The new path moved the request earlier. More of the time was then
spent waiting on presentation, so the median end-to-end gain was under
1 ms. The slow end of the distribution improved in this sample. With
two launches per build and a 95th percentile determined by only a few
switches, the size of that improvement remains uncertain. No recorded
switch used a cached image.

## Opening 24 pages

The switching runs completed the initial 24-page batch in 375.3 and
359.5 ms on the installed build, and 412.1 and 407.0 ms on the candidate.
To check the slowdown, a separate test opened 24 pages without switching
tabs. The order was installed, final, final, installed.

| Time to last page load, ms | Run 1 | Run 2 | Median |
| --- | ---: | ---: | ---: |
| Installed | 358.7 | 367.3 | 363.0 |
| Final | 404.1 | 355.3 | 379.7 |

The final build was 16.7 ms slower at the median. The ranges overlap,
and two runs per build leave the size and direction of any change
uncertain. Every run missed the 200 ms goal. These tests cannot establish
a battery improvement. See the [earlier workloads](phantom.md) for
media and session measurements.

## Regression checks

The final build skips the early switch when either tab has a phishing
warning. Going back from the warning restores the title of the committed
page. The serial run passed 374 focused Swift tests, including the
warning and opener cases. All nine Python tests passed.

The Swift suite logged 12 delayed cleanup warnings. In a separate check
of the signed app, five local pages each allocated an array of 200,000
entries. Each page was closed after loading. All five script controllers
were released within one second, and the app reported zero lingering
objects after 6.5 seconds. This small check leaves longer sessions and
the source of the suite warnings unresolved.

## How a tab reaches the screen

1. `Browser.select` resolves the destination. A matching cached image can
   be shown immediately through `PageStills`. The existing paths still
   handle new tabs, split views, sleeping tabs and transfers between windows.
2. On an ordinary selection without a matching image, the candidate
   commits the new active tab and starts attaching a loaded WebKit page
   in that same turn. The previous path waited for SwiftUI layout.
   `StageView.beginLiveSwitch` limits the change to eligible pages.
3. `StageView.show` checks ownership, keeps the old surface underneath,
   and waits for WebKit to draw. A stale callback from an earlier switch
   cannot reveal the wrong destination. The test rejects timed-out
   callbacks and records a cached image separately from the live page.
4. `WebKit` renders each test document. Yab still lets WebKit schedule
   detached tabs, with separate handling for media, pages marked to
   stay awake, and energy saving. These checks do not change the process
   sharing threshold.

## Security and privacy

| Area | Evidence and limits |
| --- | --- |
| Engine selection | Phantom excludes the Chromium payload and uses WebKit for normal tabs even if a previous browser stored a different preference. Other Yab builds keep their existing engine choices. |
| Signing | The installed copy was ad hoc signed without Hardened Runtime. The candidate and its updater are ad hoc signed with [Hardened Runtime](https://developer.apple.com/documentation/security/hardened-runtime). Strict signature verification passed. The candidate has the permissions in `yab.entitlements`, the updater has none. |
| Remaining boundary | The macOS host is outside [App Sandbox](https://developer.apple.com/documentation/security/app-sandbox). This personal build has no Developer ID, notarization or automatic update feed. Keep macOS and WebKit current, and rebuild Phantom for browser fixes. |
| Automation | The normal Phantom profile uses caller and session checks. The assistant test route now also checks developer access locally. Test worlds have additional automation permissions. Tests on them cannot prove every control of a live profile. |
| Scope | Functional tests and configuration checks cover selected app boundaries. They cannot certify that the browser or the system WebKit build is free of vulnerabilities. Real camera, microphone, access to personal data and third-party extension compatibility were not exercised. |

## Reproducing the checks

Use a full Xcode installation, an idle compiler and a visible test window.
The media test needs ffmpeg with libx264. Run from the repository root.

```sh
./build.sh phantom
python3 -B -m unittest discover -s evals/phantom
python3 -B evals/phantom/verify.py "build/Yab Phantom.app"
python3 -B evals/phantom/render.py "build/Yab Phantom.app"
python3 -B evals/phantom/speedometer.py "build/Yab Phantom.app"
python3 -B evals/phantom/workday.py "build/Yab Phantom.app" --opening-only
python3 -B evals/phantom/workday.py "build/Yab Phantom.app" --stress
```

The scripts use disposable profiles. The bundle check requires Phantom's
own identifier, Hardened Runtime, the expected entitlements and no
Chromium payload. The engine checks run with conflicting configuration
in two separate test profiles. Each one runs a local JavaScript workload
and checks the engine on the actual page.

The Speedometer runner opens the official site and requires internet
access. Use `--fullscreen` for a separate full-screen series. The
runner reports an interrupted score for diagnostics and exits with a
failure if any sample was hidden or lacked focus. Keep the viewport
size consistent within each comparison.
