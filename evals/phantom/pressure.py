"""Test window-local pressure, a real WebKit draft and active PTYs in a disposable profile."""
import argparse
import json
import os
from pathlib import Path
import signal
import statistics
import tempfile
import time

import terminals
import workday


def exercise(base, folder):
    ask = workday.ask
    time.sleep(2)

    def tabs():
        return {tab["id"]: tab for tab in ask({"do": "tabs"})["tabs"]}

    def ticks():
        return {p.name: p.stat().st_mtime_ns for p in folder.glob("tick-*")}

    ask({"do": "flood", "urls": ["yab://terminal"] * 4})
    jobs = {i for i, tab in tabs().items() if tab["url"].startswith("yab://terminal")}
    if len(jobs) != 4:
        raise RuntimeError("Missing terminal tab")
    for n, tab in enumerate(sorted(jobs), 1):
        ask({"do": "select", "id": tab})
        terminals.wait_for(lambda: len(ticks()) == n, "Local job did not start")

    draft = ask({"do": "usage-open", "url": base + "/heavy/draft"})["id"]
    if workday.load["settled"](15)["loading"]:
        raise RuntimeError("Draft page did not settle")
    setup = """(() => {
      const box = document.createElement('textarea');
      box.id = 'phantom-note';
      document.body.prepend(box);
      box.focus();
      return document.execCommand('insertText', false, 'keep this draft');
    })()"""
    if not ask({"do": "eval", "id": draft, "js": setup}).get("value"):
        raise RuntimeError("Could not edit the WebKit form")
    front = ask({"do": "usage-open", "url": base + "/heavy/front"})["id"]
    urls = {base + "/heavy/" + str(i) for i in range(12)}
    cold = {base + "/heavy/restore/" + str(i) for i in range(192)}
    ask({"do": "flood", "urls": sorted(urls)})
    ask({"do": "flood", "urls": sorted(cold), "asleep": True})
    if workday.load["settled"](20)["loading"]:
        raise RuntimeError("Background pages did not settle")
    initial = tabs()
    live = {i for i, t in initial.items() if t["url"] in urls}
    dormant = {i for i, t in initial.items() if t["url"] in cold}
    if len(live) != len(urls) or len(dormant) != len(cold):
        raise RuntimeError("Missing web pages")
    if ask({"do": "sleep", "id": draft}).get("said") != "holding something typed or picked":
        raise RuntimeError("WebKit did not report the draft")

    def check():
        row = tabs()
        if set(row) != set(initial) or not row[front]["active"]:
            raise RuntimeError("The foreground changed or a tab was lost")
        if any(row[i]["asleep"] for i in {front, draft}):
            lost = [row[i]["url"] for i in {front, draft} if row[i]["asleep"]]
            raise RuntimeError(f"Unexpected sleep of {lost}")
        if any(not row[i]["asleep"] for i in dormant):
            raise RuntimeError("Restored page was woken")
        return sum(row[i]["asleep"] for i in live)

    before = ticks()
    for level, age in [(2, 900), (4, 120)]:
        result = ask({"do": "pressure", "level": level, "age": age})
        time.sleep(.55)
        if result.get("level") != level or check() != 0:
            raise RuntimeError("Warning or a recent visit allowed premature discard")
    ask({"do": "pressure", "level": 4, "age": 900})
    start = time.monotonic()
    while check() != len(live):
        if time.monotonic() - start > 25:
            raise RuntimeError(f"Only {check()} of {len(live)} eligible tabs slept")
        time.sleep(.25)
    time.sleep(1)
    ask({"do": "pressure", "level": 1})
    if check() != len(live):
        raise RuntimeError("Discarded page woke unexpectedly")
    value = ask({"do": "eval", "id": draft, "js": "document.getElementById('phantom-note')?.value"})
    if value.get("value") != "keep this draft":
        raise RuntimeError("Draft contents changed")
    # The tab can release its WebKit backing page. Its native terminal
    # must keep running and present the original process when reselected.
    row = tabs()
    released = sum(row[i]["asleep"] for i in jobs)
    mid = ticks()
    if set(mid) != set(before) or any(mid[i] <= before[i] for i in before):
        raise RuntimeError("A terminal job stopped or was replaced under pressure")
    for tab in sorted(jobs):
        ask({"do": "select", "id": tab})
        selected = tabs()[tab]
        if not selected["active"] or selected["asleep"]:
            raise RuntimeError("Could not return to a running terminal")
    time.sleep(.6)
    after = ticks()
    if set(after) != set(mid) or any(after[i] <= mid[i] for i in mid):
        raise RuntimeError("A terminal job stopped or was replaced on return")
    return dict(eligible_slept=len(live), restored_asleep=len(dormant), original_jobs_updating=len(before),
                terminal_backing_pages_released=released, terminals_reselected=len(jobs),
                warning_discards=0, recent_discards=0, draft_preserved=True, foreground_preserved=True)


def measure(base, pid):
    """Repeated no-candidate pressure decisions, including local socket round trips."""
    ask = workday.ask
    time.sleep(3)
    live = [base + "/heavy/live-" + str(i) for i in range(8)]
    cold = [base + "/heavy/restore-" + str(i) for i in range(504)]
    ask({"do": "usage-open", "url": live[0]})
    ask({"do": "flood", "urls": cold, "asleep": True})
    # Only historical tabs predate the grace period. Do not touch or
    # re-age 504 tabs inside the measured loop.
    ask({"do": "pressure", "age": 1800, "level": 1})
    ask({"do": "flood", "urls": live[1:]})
    if workday.load["settled"](20)["loading"]:
        raise RuntimeError("Pages did not settle")

    def check():
        row = ask({"do": "tabs"})["tabs"]
        for asleep, expected in [(False, live), (True, cold)]:
            if sorted(t["url"] for t in row if t["asleep"] == asleep) != sorted(expected):
                raise RuntimeError("Unexpected live or sleeping tab set")
        if [t["url"] for t in row if t["active"]] != [live[0]]:
            raise RuntimeError("The active tab changed")

    time.sleep(1)
    check()
    request = {"do": "pressure", "level": 4}
    for _ in range(20):
        ask(request)
    samples = []
    start = workday.usage(pid)[pid][0]
    for _ in range(400):
        t = time.perf_counter_ns()
        reply = ask(request)
        samples.append((time.perf_counter_ns() - t) / 1000)
        if reply.get("level") != 4:
            raise RuntimeError("Test pressure did not take effect")
    cpu = workday.usage(pid)[pid][0] - start
    ask({"do": "pressure", "level": 1})
    check()
    return dict(restored=len(cold), live=len(live), requests=len(samples),
                round_trip_median_us=round(statistics.median(samples), 2),
                round_trip_p95_us=round(sorted(samples)[379], 2),
                app_cpu_us_per_request=round(cpu * 1e6 / len(samples), 2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("--measure", action="store_true", help="Measure pressure checks across 512 tabs")
    args = parser.parse_args()
    workday.configure_probe()
    port = workday.load["serve"]()
    with tempfile.TemporaryDirectory(prefix="phantom-pressure-") as temp:
        folder = Path(temp)
        shell = "/usr/bin/false" if args.measure else terminals.test_shell(folder)
        pid = workday.start_app(args.app.resolve(strict=True), shell, False, None, idle_sleep=True)
        try:
            base = f"http://127.0.0.1:{port}"
            print(json.dumps(measure(base, pid) if args.measure else exercise(base, folder)))
        finally:
            if Path(workday.load["SOCK"]).exists() and workday.ask({"do": "census"})["pid"] == pid:
                os.kill(pid, signal.SIGTERM)


if __name__ == "__main__":
    main()
