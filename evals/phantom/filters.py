"""Rebuild Shield in a disposable Phantom profile using only cached subscriptions."""
import argparse
import ctypes
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import time

import workday


def sample(pid):
    usage = workday.load["Rusage"]()
    if workday.load["lib"].proc_pid_rusage(pid, 2, ctypes.byref(usage)) != 0:
        raise RuntimeError("App counters unavailable")
    cpu_ms = (usage.user_time + usage.system_time) * workday.load["TICK_NS"] / 1e6
    return cpu_ms, usage.phys_footprint


def finished(previous, pid, start):
    deadline = time.monotonic() + 120
    peak = start[1]
    while time.monotonic() < deadline:
        report = workday.ask({"do": "shield"})
        if report["trouble"] or report["refreshing"]:
            raise RuntimeError("Shield failed or started a subscription refresh")
        if not report["building"] and report["build"] > previous:
            cpu, memory = sample(pid)
            report["app_cpu_ms"] = round(cpu - start[0])
            report["app_peak_mib"] = round(max(memory, peak) / 2**20)
            return report
        for _ in range(10):
            time.sleep(.02)
            peak = max(peak, sample(pid)[1])
    raise RuntimeError(f"Timed out after build {previous}, building={report['building']}, build={report['build']}")


def probe(app, subscriptions, settle=0):
    workday.configure_probe()
    folder = Path(workday.load["FOLDER"])
    world = workday.load["WORLD"]
    if not world.startswith("ph-") or folder.exists() or folder.name != f"Yab ({world})":
        raise RuntimeError("Expected an unused disposable profile")
    pid = workday.start_app(app, "/usr/bin/false", False, None)
    try:
        base = finished(0, pid, sample(pid))
        names = base["wanted_selection"]
        if not names or base["custom_sources"]:
            raise RuntimeError("Expected the default selection")
        target = folder / "Shield" / "lists"
        target.mkdir(mode=0o700, parents=True, exist_ok=True)
        for name in names:
            if Path(name).name != name:
                raise RuntimeError("Unexpected source name")
            data = (subscriptions / (name + ".txt")).read_bytes()
            with (target / (name + ".txt")).open("xb") as output:
                output.write(data)
        if settle:
            time.sleep(settle)
        start = sample(pid)
        workday.ask({"do": "shield", "rebuild": True})
        result = finished(base["build"], pid, start)
        if (result["main_thread"] or result["left"] or result["sources"] != len(names)
                or result["lists"] != result["attached_lists"] or result["rules"] != result["rules_made"]
                or result["lists"] == 0 or result["rules"] <= base["rules"]):
            raise RuntimeError("Shield did not attach the complete build off the main thread")
        return {k: result[k] for k in ("sources", "lists", "rules", "exceptions", "skipped", "convert_ms",
                                       "parse_ms", "compile_ms", "total_ms", "app_cpu_ms", "app_peak_mib")}
    finally:
        if workday.ask({"do": "census"})["pid"] == pid:
            os.kill(pid, signal.SIGTERM)
            # The compiled lists can occupy tens of MiB on each run. Only
            # remove the new probe profile after its process has exited.
            for _ in range(100):
                try:
                    os.kill(pid, 0)
                except ProcessLookupError:
                    shutil.rmtree(folder)
                    subprocess.run(["defaults", "delete", workday.load["SUITE"]], capture_output=True)
                    break
                time.sleep(.05)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("subscriptions", type=Path)
    parser.add_argument("--settle", type=float, default=0, help="Seconds to wait after startup before the rebuild")
    args = parser.parse_args()
    print(json.dumps(probe(args.app.resolve(), args.subscriptions.resolve(), args.settle)))
