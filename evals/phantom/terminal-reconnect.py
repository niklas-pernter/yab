"""Functional check with two synthetic jobs in a unique probe profile."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import signal
import subprocess
import tempfile
import time

import workday
from terminals import wait_for


def alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False


def exercise(app, baseline, upgrade_from=None):
    workday.configure_probe()
    profile = Path(workday.load["FOLDER"])
    world = workday.load["WORLD"]
    ask = workday.ask
    assert world.startswith("ph-") and not profile.exists()
    script = runpy.run_path(str(Path(__file__).with_name("agent-status.py")))["test_shell"]
    with tempfile.TemporaryDirectory(prefix="phantom-reconnect-") as path:
        folder = Path(path)
        fixture = script(folder, 1, 1)
        pid = workday.start_app(upgrade_from or app, fixture, False, None, watchdog=False)

        def rows():
            return {tab["id"]: tab["row"] for tab in ask({"do": "tabs"})["tabs"]
                    if tab["url"].startswith("yab://terminal")}

        def saved():
            result = []
            for file in profile.glob("session*.json"):
                result.extend(t for t in json.loads(file.read_text()).get("tabs", [])
                              if t.get("url") == "yab://terminal")
            return result

        def relaunch(previous):
            subprocess.run(["open", "-n", "--env", "YAB_PROBE=" + world, "--env", "YAB_MEASURE=1",
                            "--env", "SHELL=" + str(fixture), str(app)], check=True)
            for _ in range(150):
                try:
                    candidate = ask({"do": "census"}, patience=3)["pid"]
                    if candidate != previous:
                        return candidate
                except (ConnectionError, FileNotFoundError, TimeoutError):
                    pass
                time.sleep(.2)
            raise RuntimeError("No replacement probe process")

        try:
            workspace = ask({"do": "space", "workspace": True})["current"]
            ask({"do": "flood", "urls": ["yab://terminal"] * 2})
            wait_for(lambda: len(rows()) == 2, "Missing test tabs")
            ids = list(rows())
            for tab in ids:
                ask({"do": "select", "id": tab})
                wait_for(lambda: rows()[tab].startswith("Ready "), "Missing test job")
            jobs = {tab: int(label.split()[-1]) for tab, label in rows().items()}
            assert len(set(jobs.values())) == 2
            print("Opened", jobs, flush=True)
            if not baseline:
                wait_for(lambda: len(saved()) == 2, "No local terminal checkpoint")
                assert all(t["title"] == "Terminal" and "pid" not in t for t in saved())
                sockets = {}
                for t in saved():
                    key = hashlib.sha256(f"phantom-pty-v1/{profile.name}/{t['id']}".encode()).hexdigest()
                    sockets[t["id"][:8].lower()] = Path(f"/private/tmp/yab-pty-{os.getuid()}") / key
                assert set(sockets) == set(ids) and all(s.is_socket() for s in sockets.values())
            assert pid > 1 and ask({"do": "census"})["pid"] == pid
            ask({"do": "quit-ask"})
            wait_for(lambda: not alive(pid), "Probe failed to quit")
            print("After quit", len(saved()), "saved tabs,", sum(map(alive, jobs.values())), "live jobs", flush=True)
            if baseline:
                assert not saved()
                return
            assert all(map(alive, jobs.values()))
            (folder / "go").touch()
            time.sleep(.5)
            for label in ["Approval", "Finished"]:
                pid = relaunch(pid)
                ask({"do": "space", "to": workspace})
                expected = {tab: f"{label} {job}" for tab, job in jobs.items()}
                wait_for(lambda: rows() == expected, f"Missing {label} after restart, saw {rows()}")
                assert {int(p.name[4:]) for p in folder.glob("pid-*")} == set(jobs.values())
                print("Reconnected", rows(), flush=True)
                if label == "Approval":
                    assert ask({"do": "space"})["asks"] == 1
                    assert pid > 1 and ask({"do": "census"})["pid"] == pid
                    os.kill(pid, signal.SIGKILL)
                    wait_for(lambda: not alive(pid), "Probe survived SIGKILL")
                    (folder / "finish").touch()
                    time.sleep(.5)
            (folder / "reset").touch()
            wait_for(lambda: all(rows().get(t) == f"Available {jobs[t]}" for t in ids), "Live reporting failed")
            ask({"do": "select", "id": ids[0]})
            ask({"do": "unflood"})
            wait_for(lambda: not alive(jobs[ids[1]]), "Closed tab kept its job")
            wait_for(lambda: not sockets[ids[1]].exists(), "Closed tab kept its socket")
            assert alive(jobs[ids[0]])
            ask({"do": "space", "delete": workspace})
            wait_for(lambda: not alive(jobs[ids[0]]), "Closed workspace kept its job")
            wait_for(lambda: not sockets[ids[0]].exists(), "Closed workspace kept its socket")
            assert {int(p.name[4:]) for p in folder.glob("pid-*")} == set(jobs.values()), "Extra job on close"
            print("Explicit tab and workspace closes stopped only their jobs", flush=True)
        finally:
            if pid > 1 and alive(pid) and ask({"do": "census"})["pid"] == pid:
                ask({"do": "quit-ask"})
            # Let the synthetic jobs exit even if an assertion interrupted the run.
            for name in ["go", "finish", "reset"]:
                (folder / name).touch()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--baseline", action="store_true")
    mode.add_argument("--upgrade-from", type=Path, help="Start jobs with the previous app's terminal helper")
    args = parser.parse_args()
    exercise(args.app.resolve(strict=True), args.baseline,
             args.upgrade_from.resolve(strict=True) if args.upgrade_from else None)
