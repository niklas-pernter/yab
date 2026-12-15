"""Compare signed apps on the same synthetic 512-tab command field workload."""
import argparse
import json
import math
import os
from pathlib import Path
import shutil
import signal
import statistics
import subprocess
import time

import sessions
import workday


QUERIES = ("test 44", "page 31", "rust guide", "new terminal", "close tab", "cafe", "qzx")
CHECKS = QUERIES + ("caf", "café", "shell", "report a bug", "newtab", "sf")
KEYS = [text[:end] for text in QUERIES for end in range(1, len(text) + 1)]


def bookmarks(count):
    topics = ("Rust guide", "Project", "Café", "Paper", "Review", "Workshop", "Notes", "Video")
    nodes = [dict(id=sessions.key(f"link-{i}"), title=f"{topics[i % len(topics)]} {i}",
                  url=f"https://library{i % 32}.test/doc/{i}") for i in range(count)]
    return json.dumps([dict(id=sessions.key("library"), title="Library", children=nodes)]).encode()


def probe(app, session, count):
    workday.configure_probe()
    folder = Path(workday.load["FOLDER"])
    suite = workday.load["SUITE"]
    subprocess.run(["defaults", "write", suite, "search.suggest", "-bool", "false"], check=True)
    pid = workday.start_app(app, "/usr/bin/false", False, None, session=session, bookmarks=bookmarks(count))
    ask = workday.ask
    try:
        if workday.load["settled"](20)["loading"]:
            raise RuntimeError("Restored page failed to settle")
        time.sleep(.7)
        tabs = ask({"do": "tabs"})["tabs"]
        asleep = [t["id"] for t in tabs if t["asleep"]]
        if len(tabs) != 512 or len(asleep) != 510:
            raise RuntimeError("Expected 512 tabs with two awake")
        ask({"do": "box", "act": "l"})

        def cost(words):
            times = ask({"do": "box", "act": "cost", "words": words})["ms"]
            if len(times) != len(words) or min(times) <= 0:
                raise RuntimeError("Invalid thread CPU times")
            return times

        first = cost(["r"])[0]
        times = [t for _ in range(3) for t in cost(KEYS)]
        rows = {}
        for text in CHECKS:
            result = ask({"do": "ui", "typed": text})
            rows[text] = {k: result[k] for k in ("rows", "urls", "ending", "lead")}
        if not any("/heavy/" in u for u in rows["test 44"]["urls"]):
            raise RuntimeError("Tab fixture missing from suggestions")
        if count and not any(".test/doc/" in u for u in rows["rust guide"]["urls"]):
            raise RuntimeError("Bookmark fixture missing from suggestions")
        if rows["new terminal"]["rows"][0] != "New Terminal" or rows["close tab"]["rows"][0] != "Close Tab":
            raise RuntimeError("Exact command lost the first position")
        if [t["id"] for t in ask({"do": "tabs"})["tabs"] if t["asleep"]] != asleep:
            raise RuntimeError("Field queries changed tab residency")
        stats = dict(first_ms=round(first, 3), keys=len(times), median_ms=round(statistics.median(times), 3),
                     p95_ms=round(sorted(times)[math.ceil(len(times) * .95) - 1], 3),
                     total_ms=round(sum(times), 2))
        return stats, rows
    finally:
        if ask({"do": "census"})["pid"] == pid:
            os.kill(pid, signal.SIGTERM)
            for _ in range(100):
                try:
                    os.kill(pid, 0)
                except ProcessLookupError:
                    shutil.rmtree(folder)
                    subprocess.run(["defaults", "delete", suite], capture_output=True)
                    break
                time.sleep(.05)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--runs", type=int, default=2)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    workday.configure_probe()
    session = json.dumps(sessions.fixture(workday.load["serve"]())).encode()
    for count in (0, 2048):
        for run in range(args.runs):
            order = ["before", "after"]
            if run % 2:
                order.reverse()
            answers = {}
            for label in order:
                stats, answers[label] = probe(getattr(args, label).resolve(), session, count)
                print(json.dumps(dict(app=label, bookmarks=count, run=run, **stats)), flush=True)
            for text in CHECKS:
                if answers["before"][text] != answers["after"][text]:
                    raise RuntimeError(f"Changed suggestions for {text}: {answers['before'][text]} vs {answers['after'][text]}")


if __name__ == "__main__":
    main()
