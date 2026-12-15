"""Exercise the actual Ctrl+Tab and close paths with many restored tabs in a new profile."""
import argparse
import json
import os
from pathlib import Path
import signal
import statistics
import time

import workday


def check_walk(walk, expected, direction):
    urls = [tile["url"] for tile in walk["tiles"]]
    if not walk["open"] or len(urls) != len(set(urls)) or set(urls) != set(expected):
        raise ValueError("Switcher lost or duplicated a test tab")
    if urls[:2] != expected[:2] or walk["active"] != expected[0]:
        raise ValueError("Switcher changed the order of the active and most recent tabs")
    if walk["at"] != (1 if direction == 1 else len(urls) - 1):
        raise ValueError("Switcher picked the wrong tab")
    return urls


def run(base, restored=96):
    ask = workday.ask
    time.sleep(3)
    sleeping = [f"{base}/heavy/{i}" for i in range(restored)]
    ask({"do": "flood", "urls": sleeping, "asleep": True})
    first, second = [f"{base}/heavy/{i}" for i in (restored + 5, restored + 6)]
    for url in (first, second):
        tab = ask({"do": "usage-open", "url": url})
        if workday.load["settled"](15)["loading"]:
            raise RuntimeError("Test page is still loading")
        if ask({"do": "page-engine", "id": tab["id"]})["builtEngine"] != "webKit":
            raise RuntimeError("Expected WebKit")
        time.sleep(.4)

    def switch(act, direction=1):
        return ask({"do": "switcher", "act": act, "by": direction, "wait": 0.0})

    expected = [second, first, *sleeping]
    samples = []
    for iteration in range(22):
        direction = 1 if iteration % 2 == 0 else -1
        start = time.perf_counter_ns()
        walk = switch("step", direction)
        duration = (time.perf_counter_ns() - start) / 1e6
        check_walk(walk, expected, direction)
        if iteration >= 2:
            samples.append(round(duration, 3))
        cancelled = switch("cancel")
        if cancelled["open"] or cancelled["active"] != second:
            raise ValueError("Cancel switched tabs")
        time.sleep(.05)

    # Land on the previous page, return, then close the page in front.
    for current, previous in ((second, first), (first, second)):
        check_walk(switch("step"), [current, previous, *sleeping], 1)
        switch("land")
        time.sleep(.45)
        if switch("state")["active"] != previous:
            raise ValueError("Ctrl+Tab did not land on the highlighted page")
    if ask({"do": "usage-close", "id": tab["id"]}).get("closed") != 1:
        raise ValueError("Test tab did not close")
    time.sleep(.5)
    after = ask({"do": "tabs"})["tabs"]
    if [t["url"] for t in after if t["active"]] != [first]:
        raise ValueError("Close did not return to the previous live page")
    if {t["url"] for t in after if t["asleep"]} != set(sleeping):
        raise ValueError("Opening the switcher changed which pages were asleep")
    return {"restored": len(sleeping), "live": 2, "landings": 2, "closed": 1,
            "step_request_ms": samples, "median_ms": statistics.median(samples)}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("--restored", type=int, default=96)
    args = parser.parse_args()
    if args.restored < 1:
        parser.error("--restored must be positive")
    workday.configure_probe()
    port = workday.load["serve"]()
    pid = workday.start_app(args.app.resolve(strict=True), "/usr/bin/false", False, None)
    try:
        print(json.dumps(run(f"http://127.0.0.1:{port}", args.restored)))
    finally:
        if Path(workday.load["SOCK"]).exists() and workday.ask({"do": "census"})["pid"] == pid:
            os.kill(pid, signal.SIGTERM)
