"""Exercise a real idle sweep and wake in a disposable WebKit window."""
import argparse
import json
import os
from pathlib import Path
import signal
import time

import workday


def run(base):
    ask = workday.ask
    time.sleep(4)
    urls = [f"{base}/heavy/{i}" for i in range(24)]
    ask({"do": "flood", "urls": urls})
    if workday.load["settled"](20)["loading"]:
        raise RuntimeError("Pages did not load")
    def tabs():
        row = [t for t in ask({"do": "tabs"})["tabs"] if t["url"] in urls]
        if len(row) != len(urls):
            raise RuntimeError("Tab lost or navigated")
        return row
    row = tabs()
    for tab in row[:2]:
        ask({"do": "select", "id": tab["id"]})
        time.sleep(.4)
    before = tabs()
    if any(t["asleep"] for t in before) or not before[1]["active"]:
        raise RuntimeError("Unexpected initial state")
    start = time.monotonic()
    ask({"do": "census", "doze": True})
    while time.monotonic() - start < 20:
        current = tabs()
        if any(t["asleep"] for t in current[:2]) or not current[1]["active"]:
            raise RuntimeError("Idle sweep discarded active or recently used page")
        sleepers = [t["id"] for t in current if t["asleep"]]
        if len(sleepers) >= len(row) - 3:
            break
        time.sleep(.1)
    else:
        raise RuntimeError(f"Only {len(sleepers)} of {len(row)} tabs went to sleep")
    elapsed = time.monotonic() - start
    tiers = ask({"do": "stills", "lifecycle": True}).get("lifecycle")
    target = sleepers[-1]
    wake = time.time_ns() / 1e6
    ask({"do": "select", "id": target})
    if workday.load["settled"](15)["loading"]:
        raise RuntimeError("Wake timed out")
    resumed = next(t for t in tabs() if t["id"] == target)
    engine = ask({"do": "page-engine", "id": target})["builtEngine"]
    if not resumed["active"] or resumed["asleep"] or engine != "webKit":
        raise RuntimeError("The resumed tab did not come back in WebKit")
    navigation = workday.navigation_times([resumed], [resumed["url"]], wake)
    print(json.dumps(dict(slept=len(sleepers), seconds_to_threshold=round(elapsed, 3),
                          tiers=tiers, wake_loaded_ms=navigation["loaded"]["last"])))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    args = parser.parse_args()
    workday.configure_probe()
    port = workday.load["serve"]()
    pid = workday.start_app(args.app.resolve(strict=True), "/usr/bin/false", False, None, idle_sleep=True)
    try:
        run(f"http://127.0.0.1:{port}")
    finally:
        if Path(workday.load["SOCK"]).exists() and workday.ask({"do": "census"})["pid"] == pid:
            os.kill(pid, signal.SIGTERM)


if __name__ == "__main__":
    main()
