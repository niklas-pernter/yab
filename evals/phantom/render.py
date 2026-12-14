"""Measure Yab's test-only select to WebKit reveal callback, in an isolated profile."""
import argparse
import json
import math
import os
from pathlib import Path
import random
import signal
import statistics
import time

import workday


def trace_switch(trace, target):
    """A show can be a cached still. Count only the matching live reveal."""
    starts = [e for e in trace if e["e"] == "input" and e.get("what") == "select"]
    shows = [e for e in trace if e["e"] == "show"]
    reveals = [e for e in trace if e["e"] == "reveal"]
    if len(starts) != 1 or len(shows) != 1 or len(reveals) != 1:
        raise ValueError(f"Ambiguous switch: {len(starts)} inputs, {len(shows)} shows, {len(reveals)} reveals")
    start, show, reveal = starts[0], shows[0], reveals[0]
    if not show["owner"] or not target.lower().startswith(show["owner"]) or not start["t"] <= show["t"] <= reveal["t"]:
        raise ValueError("Switch identity or order mismatch")
    if not reveal["painted"]:
        raise ValueError("Stage timed out without a painted page")
    layers = [e for e in trace if e["e"] == "still"]
    cover = reveal
    if show["still"]:
        if len(layers) != 1 or layers[0].get("owner") != show["owner"]:
            raise ValueError("Missing or ambiguous preview layer")
        cover = layers[0]
        if not show["t"] <= cover["t"] <= reveal["t"]:
            raise ValueError("Preview outside switch")
    elif layers:
        raise ValueError("Unexpected preview")
    return {"cover_ms": round(1000 * (cover["t"] - start["t"]), 2),
            "show_ms": round(1000 * (show["t"] - start["t"]), 2),
            "reveal_ms": round(1000 * (reveal["t"] - start["t"]), 2),
            "wait_ms": reveal["ms"], "still": bool(show["still"])}


def summarize(samples):
    def stats(key):
        values = sorted(s[key] for s in samples)
        return {"median": round(statistics.median(values), 2),
                "p95": values[math.ceil(.95 * len(values)) - 1], "max": values[-1]}
    return {"switches": len(samples), "stills": sum(s["still"] for s in samples),
            **{k: stats(k) for k in ("show_ms", "cover_ms", "wait_ms", "reveal_ms")}}


def switches(tabs):
    ask = workday.ask
    records = []
    for tab in tabs:
        ask({"do": "stagetrace"})
        selected = ask({"do": "select", "id": tab["id"]})
        if selected["id"] != tab["id"]:
            raise ValueError("Wrong active tab")
        time.sleep(.35)
        trace = ask({"do": "stagetrace"})["trace"]
        if not any(e["e"] == "reveal" for e in trace):
            time.sleep(.9)
            trace.extend(ask({"do": "stagetrace"})["trace"])
        try:
            records.append(trace_switch(trace, tab["id"]))
        except ValueError:
            print("Failed sample", tab["id"], [e for e in trace if e["e"] in ("input", "show", "still", "reveal")])
            raise
    return records


def cache_summary():
    report = workday.ask({"do": "stills", "lifecycle": True})
    return {k: report[k] for k in ("on", "budget", "count", "bytes", "near", "reduced",
                                   "hits", "misses", "captures", "failed", "lifecycle") if k in report}


def run(pid, base, restored=0):
    ask = workday.ask
    time.sleep(7)
    sleeping = {f"{base}/heavy/{1000+i}" for i in range(restored)}
    if sleeping:
        ask({"do": "flood", "urls": sorted(sleeping), "asleep": True})
        time.sleep(1)
    urls = [f"{base}/heavy/{i}" for i in range(24)]
    start = time.time_ns() / 1e6
    ask({"do": "flood", "urls": urls})
    if workday.load["settled"](12)["loading"]:
        raise RuntimeError("Batch did not finish")
    opened = ask({"do": "tabs"})["tabs"]
    if sleeping and {t["url"] for t in opened if t["asleep"]} != sleeping:
        raise ValueError("Expected all restored tabs to be asleep before switching")
    tabs = [t for t in opened if t["url"] in urls]
    if len(tabs) != len(urls):
        raise ValueError("Missing test tabs")
    random.Random(41).shuffle(tabs)
    anchor = tabs.pop()
    ask({"do": "select", "id": anchor["id"]})
    ask({"do": "usage-background", "hide": False})
    time.sleep(1)
    if ask({"do": "eval", "id": anchor["id"], "js": "document.hidden"})["value"]:
        raise RuntimeError("Test window hidden")
    print("processes", ask({"do": "processes"})["count"], flush=True)
    workday.ask({"do": "stills", "reset": True})
    out = {"cache": {}}
    for name in ("first", "revisit"):
        records = switches(tabs)
        out["cache"][name] = cache_summary()
        print(name, summarize(records), out["cache"][name], flush=True)
        out[name] = records
    # Ask only after timing. The engine probe can build an unbuilt page.
    engines = [ask({"do": "page-engine", "id": tab["id"]}) for tab in [anchor] + tabs]
    if not all(e["engine"] == e["builtEngine"] == "webKit" for e in engines):
        raise RuntimeError("Expected WebKit for every measured tab")
    out["webkit_tabs"] = len(engines)
    if sleeping:
        if {t["url"] for t in ask({"do": "tabs"})["tabs"] if t["asleep"]} != sleeping:
            raise ValueError("Switching changed the set of sleeping tabs")
        out["restored_tabs"] = len(sleeping)
    if ask({"do": "eval", "id": tabs[-1]["id"], "js": "document.hidden"})["value"]:
        raise RuntimeError("Test window hidden")
    out["loading"] = workday.navigation_times([anchor] + tabs, urls, start)
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("--unthrottled", action="store_true")
    parser.add_argument("--restored", type=int, default=0, help="Additional sleeping tabs in the same window")
    args = parser.parse_args()
    if not 0 <= args.restored <= 1000:
        parser.error("--restored must be between 0 and 1000")
    workday.configure_probe()
    port = workday.load["serve"]()
    pid = workday.start_app(args.app.resolve(strict=True), "/usr/bin/false", args.unthrottled, None)
    try:
        print(json.dumps(run(pid, f"http://127.0.0.1:{port}", args.restored)))
    finally:
        if Path(workday.load["SOCK"]).exists() and workday.ask({"do": "census"})["pid"] == pid:
            os.kill(pid, signal.SIGTERM)


if __name__ == "__main__":
    main()
