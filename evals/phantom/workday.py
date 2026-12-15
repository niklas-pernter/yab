"""Local-only Yab workday check. Run from the repo root with an app path.

Uses the same heavy pages and process counters as ./load, plus a local
scrolling feed, silent 1080p60 video and simulated coding sessions. Needs ffmpeg.
Each invocation creates a unique test world and never opens a personal tab.
"""
import argparse
import base64
import http.server
import json
import os
from pathlib import Path
import random
import runpy
import signal
import subprocess
import tempfile
import threading
import time
import uuid

FEED = """<!doctype html><meta charset=utf-8><title>Test feed</title>
<style>body{margin:auto;width:560px;font:16px system-ui;background:#16191c;color:white}
article{padding:22px;border-bottom:1px solid #40484e}
video{width:100%;position:sticky;top:0}</style>
<video muted playsinline loop></video>
<main></main>
<script>
let main = document.querySelector('main'), video = document.querySelector('video');
function add(n) {
  for (let i = 0; i < n; ++i) {
    let row = document.createElement('article');
    row.innerHTML = '<b>Post ' + main.children.length + '</b><p>' + 'Local browser benchmark. '.repeat(3) + '</p>';
    main.appendChild(row);
  }
}
add(120);
let frames = [], request, visibilityLog = [];
document.addEventListener('visibilitychange', () => visibilityLog.push([Math.round(performance.now()), document.hidden]));
function start() {
  visibilityLog = [[Math.round(performance.now()), document.hidden]];
  let last = performance.now();
  function next(now) {
    frames.push(now - last);
    last = now;
    scrollBy(0, 12);
    if (scrollY + innerHeight + 1500 > document.body.scrollHeight) add(15);
    request = requestAnimationFrame(next);
  }
  request = requestAnimationFrame(next);
}
function finish() {
  cancelAnimationFrame(request);
  const values = frames.slice(1).sort((a,b) => a-b);
  return [values.length, values[Math.floor(values.length * 0.95)] ?? null, scrollY, document.hidden];
}
let playback = [];
function playClip() {
  const record = e => playback.push([e.type, Math.round(video.currentTime * 1000),
                                    document.hidden, video.error?.code || 0]);
  document.addEventListener('visibilitychange', record);
  for (const type of ['playing', 'waiting', 'pause', 'ended', 'error']) video.addEventListener(type, record);
  const bytes = Uint8Array.from(atob('CLIP'), c => c.charCodeAt(0));
  video.src = URL.createObjectURL(new Blob([bytes], {type:'video/mp4'}));
  video.play();
}
function quality() {
  let q = video.getVideoPlaybackQuality();
  return [q.totalVideoFrames, q.droppedVideoFrames, video.videoWidth, video.paused];
}
</script>"""


def start_app(path, shell, unthrottled, trace, *, test_engine_override=False, watchdog=True, idle_sleep=False,
              session=None, bookmarks=None):
    assert not Path(load["FOLDER"]).exists()
    if session is not None or bookmarks is not None:
        folder = Path(load["FOLDER"])
        folder.mkdir(mode=0o700)
        for name, data in [("session", session), ("bookmarks", bookmarks)]:
            if data is not None:
                with (folder / (name + ".json")).open("xb") as target:
                    target.write(data)
    for key, value in [("bench", "true"), ("welcomed", "true"), ("tabs.sleep", "true" if idle_sleep else "false")]:
        subprocess.run(["defaults", "write", load["SUITE"], key, "-bool", value], check=True)
    if unthrottled:
        subprocess.run(["defaults", "write", load["SUITE"], "pages.inactive", "-string", "none"], check=True)
    logging = ["--stderr", str(trace.absolute()), "--env", "YAB_OPEN_TRACE=1"] if trace else []
    override = ["--env", "YAB_ENGINE=chromium"] if test_engine_override else []
    subprocess.run(["open", "-n", *logging, *override, "--env", "YAB_PROBE=" + load["WORLD"], "--env", "YAB_MEASURE=1",
                    "--env", "YAB_SWITCH_ISOLATE_WEBKIT=1", *(["--env", "YAB_HANGS=1"] if watchdog else []),
                    "--env", "SHELL=" + str(shell), str(path)], check=True)
    for _ in range(150):
        if Path(load["SOCK"]).exists():
            return ask({"do": "census"})["pid"]
        time.sleep(.2)
    raise RuntimeError("Test app did not start")


def sample(pid, seconds, work=None):
    start = usage(pid)
    t = time.monotonic()
    if work:
        work()
    time.sleep(max(0, seconds - (time.monotonic() - t)))
    end = usage(pid)
    duration = time.monotonic() - t
    # Include the CPU time of WebKit processes born during the opening burst.
    for p in end.keys() - start.keys():
        start[p] = (0, 0, 0, "")
    counts = load["over"](start, end, duration)
    return dict(cpu=round(counts["cpu"], 2), app_cpu=round(100 * (end[pid][0] - start[pid][0]) / duration, 2),
                wakes=round(counts["wakes"]), processes=counts["procs"],
                mb=round(counts["mb"]), seconds=round(duration, 1))


def navigation_times(tabs, urls, started_ms):
    """Read recorded events after sampling. No polling or injected timers in the load path."""
    expected = set(urls)
    phases = {k: [] for k in ("start", "request", "response", "interactive", "loaded")}
    for tab in tabs:
        if tab["url"] not in expected:
            continue
        value = ask({"do": "eval", "id": tab["id"], "js": """(() => {
            const n = performance.getEntriesByType("navigation")[0];
            if (!n || n.loadEventEnd <= 0 || document.readyState !== "complete" ||
                window.heap?.length !== 200000 || document.querySelectorAll("td").length !== 3000) return null;
            return [location.href, performance.timeOrigin, n.requestStart, n.responseEnd,
                    n.domInteractive, n.loadEventEnd];
        })()"""})["value"]
        if not value or value[0] != tab["url"]:
            raise RuntimeError("A benchmark page did not finish its full workload")
        expected.remove(tab["url"])
        offset = value[1] - started_ms
        times = [offset, *(offset + delta for delta in value[2:])]
        # Network markers can overlap by a few ms in WebKit. The page
        # must still reach interactive before completing its load event.
        if offset < -2 or not (offset <= times[-2] <= times[-1] <= 15000) or times[-1] < 0:
            raise RuntimeError(f"Invalid page timing or load timeout: {times}")
        for phase, elapsed in zip(phases.values(), times):
            phase.append(round(elapsed, 1))
    if expected or len(urls) != len(phases["loaded"]):
        raise RuntimeError(f"Missing {len(expected)} benchmark pages")
    return {stage: {"first": min(values), "last": max(values)} for stage, values in phases.items()}


def foreground_loads(base):
    """Time normal foreground opens while the original tabs and sessions stay alive."""
    durations = []
    for i in range(5):
        # Allow the browser's normal spare to replenish between user actions.
        time.sleep(2)
        url = f"{base}/heavy/{100 + i}"
        started_ms = time.time_ns() / 1e6
        tab = ask({"do": "usage-open", "url": url, "foreground": True})
        try:
            load["settled"](10)
            actual = next(t for t in ask({"do": "tabs"})["tabs"] if t["id"] == tab["id"])
            events = navigation_times([actual], [url], started_ms)
            if ask({"do": "eval", "id": tab["id"], "js": "document.hidden"})["value"]:
                raise RuntimeError("The foreground tab was hidden")
            durations.append(events["loaded"]["last"])
        finally:
            ask({"do": "usage-close", "id": tab["id"]})
    return durations


def run(pid, base, opening_only, stress):
    pages, sessions = (96, 16) if stress else (24, 8)
    time.sleep(7)
    urls = [base + "/heavy/" + str(i) for i in range(pages)]
    result = {"pages": pages}
    started_ms = None
    def flood():
        nonlocal started_ms
        started = time.monotonic()
        started_ms = time.time_ns() / 1e6
        ask({"do": "flood", "urls": urls})
        result["command_ms"] = round((time.monotonic() - started) * 1000, 1)
    result["open"] = sample(pid, 10, flood)
    status = ask({"do": "census"})
    assert status["built"] >= pages and not status["loading"], status
    tabs = lambda: ask({"do": "tabs"})["tabs"]
    if opening_only:
        result["navigation_ms"] = navigation_times(tabs(), urls, started_ms)
        return result
    print("opening", result, flush=True)
    time.sleep(17)
    result["idle"] = sample(pid, 10)
    ids = [t["id"] for t in tabs() if t["url"].startswith(base + "/heavy/")]
    assert len(ids) == len(urls), len(ids)
    random.seed(41)
    result["switch_ms"] = [round(gap, 1) for gap in load["switching"](ids)]
    print("hidden tabs", result, flush=True)
    urls_for_work = [base + "/work/" + str(i) for i in range(sessions)]
    ask({"do": "flood", "urls": urls_for_work})
    load["settled"](10)
    working = [t["id"] for t in tabs() if t["url"] in urls_for_work]
    assert len(working) == sessions
    def counters():
        return [ask({"do": "eval", "id": tab, "js": "window.count"})["value"] for tab in working]
    before = counters()
    feed = ask({"do": "usage-open", "url": base + "/feed", "foreground": True})["id"]
    ask({"do": "usage-background", "hide": False})
    if load["settled"](15)["loading"]:
        raise RuntimeError("Feed did not finish loading")
    time.sleep(2)
    def js(code):
        return ask({"do": "eval", "id": feed, "js": code})["value"]
    if js("document.hidden") or not any(t["id"] == feed and t["active"] for t in tabs()):
        raise RuntimeError("Feed window was hidden before scrolling")
    result["coding_tabs"] = sample(pid, 6)
    js("start(); true")
    result["scroll"] = sample(pid, 10)
    result["scroll_frames_p95ms_y_hidden"] = js("finish()")
    print("scroll", result["scroll_frames_p95ms_y_hidden"], "visibility", js("visibilityLog"), flush=True)
    if not result["scroll_frames_p95ms_y_hidden"][0] or any(event[1] for event in js("visibilityLog")):
        raise RuntimeError("Scrolling did not stay visible")
    js("playClip(); true")
    time.sleep(2)
    initial = js("quality()")
    result["play"] = sample(pid, 10)
    final = js("quality()")
    result["video_frames_dropped_width_paused"] = [final[0]-initial[0], final[1]-initial[1], *final[2:]]
    result["playback_events"] = js("playback")
    result["visibility_ms_hidden"] = js("visibilityLog")
    result["playback_passed"] = (final[0] > initial[0] and final[2] == 1920 and not final[3]
                                 and not any(e[0] in ("error", "pause") for e in result["playback_events"])
                                 and not any(event[1] for event in result["visibility_ms_hidden"]))
    js("video.pause(); true")
    print("playback", result["video_frames_dropped_width_paused"], result["playback_events"], flush=True)
    result["foreground_load_ms"] = foreground_loads(base)
    result["session_updates"] = [b - a for a, b in zip(before, counters())]
    assert min(result["session_updates"]) > 0, "A coding tab stopped updating"
    result["navigation_ms"] = navigation_times(tabs(), urls, started_ms)
    return result


def measure(args, shell, handler):
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        pid = start_app(args.app.resolve(strict=True), shell, args.unthrottled, args.trace)
        try:
            result = run(pid, "http://127.0.0.1:" + str(server.server_port), args.opening_only, args.stress)
            print(json.dumps(result, sort_keys=True), flush=True)
            if result.get("playback_passed") is False:
                raise RuntimeError(f"Playback interrupted: {result['playback_events']}")
            if not args.opening_only:
                if any(hidden for _, hidden in result["visibility_ms_hidden"]):
                    raise RuntimeError("Feed hidden while measuring scrolling or playback")
                if result["scroll_frames_p95ms_y_hidden"][2] <= 0:
                    raise RuntimeError("The feed did not scroll")
        finally:
            if Path(load["SOCK"]).exists() and ask({"do": "census"})["pid"] == pid:
                os.kill(pid, signal.SIGTERM)
            server.shutdown()


def configure_probe():
    global load, ask, usage
    os.environ["YAB_LOAD_WORLD"] = "ph-" + uuid.uuid4().hex[:10]
    load = runpy.run_path(str(Path(__file__).resolve().parents[2] / "load"))
    ask, usage = load["ask"], load["usage"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("--opening-only", action="store_true", help="Only run the tab burst. No ffmpeg required.")
    parser.add_argument("--stress", action="store_true", help="96 heavy tabs and 16 simulated coding tabs updating local logs.")
    parser.add_argument("--trace", type=Path, help="Record main-thread opening steps to a new file.")
    parser.add_argument("--unthrottled", action="store_true", help="Use WebKit's .none scheduling policy in this test.")
    args = parser.parse_args()
    if args.trace:
        args.trace.touch(mode=0o600, exist_ok=False)
    configure_probe()
    if args.opening_only:
        return measure(args, "/usr/bin/false", load["Pages"])
    with tempfile.TemporaryDirectory(prefix="phantom-") as tmp:
        folder = Path(tmp)
        session = b"""<!doctype html><meta charset=utf-8><title>Local task</title>
        <pre></pre><script>
        window.count = 0;
        const log = document.querySelector('pre');
        setInterval(() => {
          const line = document.createElement('div');
          line.textContent = (++window.count) + ' checked local changes '.repeat(4);
          log.append(line);
          if (log.childElementCount > 1000) log.firstChild.remove();
        }, 100);
        </script>"""
        video = folder / "clip.mp4"
        subprocess.run(["ffmpeg", "-v", "error", "-nostdin", "-f", "lavfi", "-i",
                        "testsrc2=size=1920x1080:rate=60", "-t", "16", "-c:v", "libx264",
                        "-threads", "4", "-crf", "31", "-preset", "veryfast", str(video)], check=True)
        content = FEED.replace("CLIP", base64.b64encode(video.read_bytes()).decode()).encode()
        class Handler(load["Pages"]):
            def do_GET(self):
                if self.path.startswith("/work/"):
                    payload = session
                elif self.path == "/feed":
                    payload = content
                else:
                    return super().do_GET()
                self.send_response(200)
                self.send_header("Content-Type", "text/html")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)
        measure(args, "/usr/bin/false", Handler)


if __name__ == "__main__":
    main()
