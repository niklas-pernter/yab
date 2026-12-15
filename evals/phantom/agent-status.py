"""Exercise OSC 7501 publications and titles on real PTYs in a disposable app."""
import argparse
import json
import os
from pathlib import Path
import shlex
import signal
import sys
import tempfile
import time

from terminals import wait_for
import workday


def test_shell(folder, ticks, branches, grid="none"):
    job = folder / "status.py"
    job.write_text(r'''
import base64
import os
from pathlib import Path
import sys
import time

ticks, branches = map(int, sys.argv[1:3])
grid = sys.argv[3]
lines = {
    "none": "",
    "ascii": "    let task = try await run(workspace: current, cwd: folder, options: [.debug])",
    "mixed": "│ ✓ src/commands/サンプル.swift │ +135 −92 │ compiling “café” ━━━━━━━━━━━━━━━━━━━━ 75%",
}
block = ("\033[36m" + lines[grid] + "\033[0m\n") * 128 if grid != "none" else ""
base = Path(__file__).parent
pid = os.getpid()


def report(state, fields="", title=""):
    if title:
        label = f"⠋ \u202e{title} {pid}\u200b".encode()
        fields += ":title=" + base64.b64encode(label).decode()
    return f"\033]7501;state={state}{fields}\007"


def wait_for_file(name):
    for _ in range(2000):
        if (base / name).exists():
            return
        time.sleep(.02)
    raise RuntimeError(name)


print(f"\033]0;⠹ \u202eReady {pid}\u200b\007" + report("working", ":app=fixture"), end="", flush=True)
(base / f"pid-{pid}").touch()
wait_for_file("go")
start = time.monotonic()
for tick in range(ticks):
    payload = "".join(report("working", f":id=run/task/{i}:progress={tick % 101}") for i in range(branches))
    print(f"\033]0;{chr(0x2801 + tick % 12)} Ready {pid}\007" + block + payload, end="", flush=True)
    time.sleep(max(0, start + (tick + 1) / 10 - time.monotonic()))
print(report("blocked", ":id=run/request:kind=permission", "Approval"), end="", flush=True)
wait_for_file("finish")
print(report("clear", ":id=run") + report("done", title="Finished"), end="", flush=True)
wait_for_file("reset")
print(report("clear") + f"\033]0;⠋ Available {pid}\007", end="", flush=True)
time.sleep(30)
''')
    shell = folder / "test-shell"
    command = shlex.join([sys.executable, "-I", str(job), str(ticks), str(branches), grid])
    shell.write_text("#!/bin/bash\nset -m\n" + command + "\n")
    shell.chmod(0o700)
    return shell


def exercise(pid, folder, sessions, ticks, branches, grid="none"):
    ask = workday.ask
    ask({"do": "space", "workspace": True})
    ask({"do": "flood", "urls": ["yab://terminal"] * sessions})

    def tabs():
        return {t["id"]: t["row"] for t in ask({"do": "tabs"})["tabs"] if t["url"].startswith("yab://terminal")}

    ids = list(tabs())
    if len(ids) != sessions:
        raise RuntimeError("Unexpected initial terminal count")
    jobs = {}
    for tab in ids:
        ask({"do": "select", "id": tab})
        wait_for(lambda: len(list(folder.glob("pid-*"))) == len(jobs) + 1, "Missing job")
        added = {f.name[4:] for f in folder.glob("pid-*")} - set(jobs.values())
        if len(added) != 1:
            raise RuntimeError("A shell was replaced")
        jobs[tab] = added.pop()

    def all_show(label):
        return tabs() == {key: f"{label} {job}" for key, job in jobs.items()}

    wait_for(lambda: all_show("Ready"), "Shell title lost or contained hidden characters")
    ask({"do": "usage-open", "url": "http://127.0.0.1:" + str(workday.load["serve"]()) + "/light/front"})
    if workday.load["settled"](15)["loading"]:
        raise RuntimeError("Front page did not settle")
    # Leave startup and the initial inactive view cleanup outside
    # the sustained-output measurement.
    time.sleep(2 if grid == "none" else 8)
    start = workday.usage(pid)[pid]
    (folder / "go").touch()
    time.sleep(ticks / 10)
    wait_for(lambda: all_show("Approval"), "A blocked child failed to take priority")
    stop = workday.usage(pid)[pid]
    if ask({"do": "space"})["asks"] != 1:
        raise RuntimeError("Workspace lost the blocked indicator")
    (folder / "finish").touch()
    wait_for(lambda: all_show("Finished"), "A descendant survived clear or a completion was lost")
    if ask({"do": "space"})["asks"] != 0:
        raise RuntimeError("Workspace still waiting for approval")
    (folder / "reset").touch()
    wait_for(lambda: all_show("Available"), "Root clear failed to restore the title")
    if {f.name[4:] for f in folder.glob("pid-*")} != set(jobs.values()):
        raise RuntimeError("Job identities changed")
    return dict(terminals=sessions, ticks=ticks, working_reports=sessions * ticks * branches,
                output=grid, lines=0 if grid == "none" else sessions * ticks * 128,
                app_cpu_ms=round(1000 * (stop[0] - start[0])), app_wakeups=stop[1] - start[1],
                start_mib=round(start[2] / 2**20, 1), end_mib=round(stop[2] / 2**20, 1),
                ready=True, approval=True, completed=True, restored=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("--sessions", type=int, choices=range(1, 33), default=16)
    parser.add_argument("--ticks", type=int, choices=range(1, 301), default=80)
    parser.add_argument("--branches", type=int, choices=range(1, 128), default=16)
    parser.add_argument("--grid", choices=("none", "ascii", "mixed"), default="none",
                        help="Print 128 lines per job per tick in addition to agent status messages.")
    args = parser.parse_args()
    workday.configure_probe()
    with tempfile.TemporaryDirectory(prefix="phantom-reports-") as path:
        folder = Path(path)
        shell = test_shell(folder, args.ticks, args.branches, args.grid)
        pid = workday.start_app(args.app.resolve(strict=True), shell, False, None)
        try:
            print(json.dumps(exercise(pid, folder, args.sessions, args.ticks, args.branches, args.grid)))
        finally:
            if Path(workday.load["SOCK"]).exists() and workday.ask({"do": "census"})["pid"] == pid:
                os.kill(pid, signal.SIGTERM)


if __name__ == "__main__":
    main()
