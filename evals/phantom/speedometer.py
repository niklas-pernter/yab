"""Run BrowserBench Speedometer 3.1 with its default workloads in a fresh Phantom test world."""
import argparse
import json
import math
import os
from pathlib import Path
import signal
import time

import workday

URL = "https://browserbench.org/Speedometer3.1/"
STATE = """(() => {
    const read = s => document.querySelector(s)?.textContent.trim() ?? '';
    const start = document.querySelector('#home .start-tests-button');
    return {version: read('#home .version'), url: location.origin + location.pathname,
        viewport: [innerWidth, innerHeight], hidden: document.hidden, focused: document.hasFocus(),
        ready: !!start && !start.disabled && document.readyState === 'complete',
        progress: read('#info-progress'), score: read('#result-number'),
        uncertainty: read('#confidence-number'), valid: !!document.querySelector('#summary.valid')};
})()"""


def check_score(state, samples, lost_key):
    try:
        score = float(state["score"])
    except (TypeError, ValueError):
        score = math.nan
    if not state["valid"] or not math.isfinite(score) or score <= 0 or state["version"] != "3.1":
        raise RuntimeError(f"Invalid BrowserBench score: {state}")
    return {**state, "samples": len(samples),
            "unfocused_samples": sum(not s["focused"] for s in samples),
            "hidden_samples": sum(s["hidden"] for s in samples),
            "inactive_window_samples": lost_key}


def run(url, fullscreen):
    ask = workday.ask
    time.sleep(2)
    ask({"do": "resize", "width": 1280, "height": 840, "steps": 1})
    tabs = ask({"do": "tabs"})["tabs"]
    if len(tabs) > 1:
        raise RuntimeError("Unexpected tabs in test profile")
    if tabs:
        tab = ask({"do": "go", "id": tabs[0]["id"], "url": url})
    else:
        tab = ask({"do": "usage-open", "url": url})
    if workday.load["settled"](60)["loading"]:
        raise RuntimeError("Speedometer did not load")

    def js(code):
        return ask({"do": "eval", "id": tab["id"], "js": code})["value"]

    ask({"do": "usage-background", "hide": False})
    if fullscreen:
        ask({"do": "ui", "fullscreen": True})
        time.sleep(2)
        if not ask({"do": "window"})["full"]:
            raise RuntimeError("The test window did not enter full screen")
    # Move keyboard focus from the blank tab's address field into the page.
    for _ in range(6):
        time.sleep(.35)
        if ask({"do": "page-keys", "keys": [], "focus": True})["key"]:
            break
    page = ask({"do": "page-engine", "id": tab["id"]})
    if page["builtEngine"] != "webKit":
        raise RuntimeError("Expected WebKit")
    initial = js(STATE)
    if initial["version"] != "3.1" or initial["url"] != url or not initial["ready"]:
        raise RuntimeError("Expected the Speedometer 3.1 homepage")
    print("before", initial, flush=True)
    width, height = initial["viewport"]
    if width < 850 or height < 650 or initial["hidden"]:
        raise RuntimeError("A visible viewport of at least 850 by 650 is required")
    samples = [initial]
    lost_key = 0
    js("document.querySelector('#home .start-tests-button').click(); true")
    start = time.monotonic()
    while time.monotonic() - start < 240:
        time.sleep(6)
        state = js(STATE)
        samples.append(state)
        if not state["focused"]:
            window = ask({"do": "window", "wait": 0})
            lost_key += int(not window["active"] or not window["key"])
            print("window", {k: window[k] for k in ("active", "key", "sheet", "modal")}, flush=True)
        if state["viewport"] != initial["viewport"] or state["url"] != url:
            raise RuntimeError(f"Benchmark page changed during test: {state}")
        if state["score"]:
            return check_score(state, samples, lost_key)
        if len(samples) >= 4 and all(s["hidden"] for s in samples[-3:]):
            raise RuntimeError("Benchmark window stayed hidden. Discarding incomplete run.")
        print("progress", state["progress"], "focus", state["focused"], "hidden", state["hidden"], flush=True)
    raise RuntimeError("No official score after four minutes")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("--fullscreen", action="store_true", help="Use only the test window in full screen")
    args = parser.parse_args()
    workday.configure_probe()
    pid = workday.start_app(args.app.resolve(strict=True), "/usr/bin/false", False, None, watchdog=False)
    try:
        result = run(URL, args.fullscreen)
        print(json.dumps(result), flush=True)
        if result["hidden_samples"] or result["unfocused_samples"]:
            raise SystemExit("Diagnostic only. The benchmark lost visibility or keyboard focus.")
    finally:
        if Path(workday.load["SOCK"]).exists() and workday.ask({"do": "census"})["pid"] == pid:
            try:
                if args.fullscreen:
                    workday.ask({"do": "ui", "fullscreen": False})
                    time.sleep(1)
            finally:
                os.kill(pid, signal.SIGTERM)


if __name__ == "__main__":
    main()
