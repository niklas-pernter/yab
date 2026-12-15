"""Restore a generated row, save it through Yab, then boot its bytes in a new profile."""
import argparse
import json
import os
from pathlib import Path
import signal
import subprocess
import time
import uuid

import workday


def key(name):
    return str(uuid.uuid5(uuid.NAMESPACE_URL, "https://restore.test/" + name)).upper()


def fixture(port):
    tabs = []
    for i in range(512):
        tab = dict(url=f"http://127.0.0.1:{port}/heavy/{i}", id=key(f"tab-{i}"),
                   title=f"Page {i}", name=f"Test {i}", visits=3, engine="webKit")
        if i < 128:
            group = i // 16
            tab.update(kept=True, folder=key(f"group-{group}"), folderName=f"Group {group}",
                       folderOpen=True, folderPath=[dict(id=key("top"), name="Work 🧰", open=True)])
        tabs.append(tab)
    pairs = [dict(first=2, second=3, share=0.375), dict(first=510, second=511, share=0.5)]
    return dict(tabs=tabs, active=510, pairs=pairs)


def check_disk(saved, original):
    expected = original["tabs"]
    tabs = saved["tabs"]
    if [t["id"] for t in tabs] != [t["id"] for t in expected]:
        raise RuntimeError("Saved tab identities or ordering changed")
    if saved.get("nothingInFront") or saved["active"] != 450:
        raise RuntimeError("Quit did not save the latest selection")
    for i, tab in enumerate(tabs):
        if tab["url"] != expected[i]["url"] or tab["name"] != expected[i]["name"]:
            raise RuntimeError(f"Tab {i} lost its URL or name")
        if i < 128 and (not tab.get("kept") or tab["folder"] != expected[i]["folder"]
                        or tab["folderPath"][0]["id"] != key("top")):
            raise RuntimeError(f"Lost folder membership for tab {i}")
    if saved.get("pairs") != original["pairs"]:
        raise RuntimeError("Saved split positions or ratios changed")


def probe(app, data, original, front):
    workday.configure_probe()
    pid = workday.start_app(app, "/usr/bin/false", False, None, session=data)
    ask = workday.ask
    try:
        if workday.load["settled"](20)["loading"]:
            raise RuntimeError("Restored pages did not finish")
        time.sleep(0.6)
        row = ask({"do": "tabs"})["tabs"]
        want = original["tabs"]
        expected = [t["id"][:8].lower() for t in want]
        if [t["id"] for t in row] != expected or [t["url"] for t in row] != [t["url"] for t in want]:
            raise RuntimeError(f"Unexpected identities, URLs or tab order in {len(row)} restored tabs")
        if [i for i, tab in enumerate(row) if tab["active"]] != [front]:
            raise RuntimeError("Wrong front tab")
        awake = [i for i, tab in enumerate(row) if not tab["asleep"]]
        if awake != ([510, 511] if front == 510 else [front]):
            raise RuntimeError(f"Restoration woke the wrong pages: {awake[:20]}")
        for i, tab in enumerate(row):
            path = ["Work 🧰", f"Group {i // 16}"] if i < 128 else []
            if tab["folderPath"] != path or tab["kept"] != (i < 128):
                raise RuntimeError(f"Unexpected folder for tab {i}: {tab['folderPath']}")
        split = ask({"do": "split"})
        pairs = [dict(first=expected[p["first"]], second=expected[p["second"]], share=p["share"])
                 for p in original["pairs"]]
        if split["pairs"] != pairs:
            raise RuntimeError(f"Unexpected splits: {split['pairs']}")
        for i in awake:
            if ask({"do": "page-engine", "id": row[i]["id"]})["builtEngine"] != "webKit":
                raise RuntimeError("Unexpected engine")
        stats = ask({"do": "startup"})
        times = [ms for name, ms in stats["stages"] if name == "session"]
        if len(times) != 1:
            raise RuntimeError(f"Expected one session stage, got {times}")
        if front != 450:
            ask({"do": "select", "id": expected[450]})
            if workday.load["settled"](15)["loading"]:
                raise RuntimeError("New selection failed to load")
        if ask({"do": "census"})["pid"] != pid:
            raise RuntimeError("App changed before quit")
        # Ask only the matching test process to quit through AppKit so
        # the normal window and session shutdown handlers run.
        subprocess.run(["osascript", "-l", "JavaScript", "-e", """
            ObjC.import("AppKit")
            function run(args) {
                const app = $.NSRunningApplication.runningApplicationWithProcessIdentifier(Number(args[0]))
                if (!app || ObjC.unwrap(app.bundleURL.path) !== args[1] || !app.terminate)
                    throw new Error("Failed to quit disposable app")
            }
        """, str(pid), str(app)], check=True)
        for _ in range(200):
            try:
                os.kill(pid, 0)
            except ProcessLookupError:
                break
            time.sleep(.05)
        else:
            raise RuntimeError("Quit did not finish")
        saved = (Path(workday.load["FOLDER"]) / "session.json").read_bytes()
        check_disk(json.loads(saved), original)
        return dict(tabs=len(row), awake=awake, session_ms=times[0], window_ms=stats["marks"].get("window")), saved
    finally:
        if Path(workday.load["SOCK"]).exists():
            try:
                if workday.load["call"]({"do": "census"}, 3)["pid"] == pid:
                    os.kill(pid, signal.SIGTERM)
            except (FileNotFoundError, ConnectionRefusedError, ProcessLookupError):
                pass


def recovery(app):
    """A corrupt row must be preserved in full. A new field must remain readable."""
    row = {"tabs": [{"id": key("single"), "title": "Saved", "url": "https://saved.test/"}],
           "active": 0, "nothingInFront": True, "future": {"version": 10}}
    good = json.dumps(row).encode()
    for data, intact in ((good, True), (good[:-2], False)):
        workday.configure_probe()
        pid = workday.start_app(app, "/usr/bin/false", False, None, session=data)
        try:
            tabs = workday.ask({"do": "tabs"})["tabs"]
            saved = [t for t in tabs if t["url"] == row["tabs"][0]["url"]]
            backups = list(Path(workday.load["FOLDER"]).glob("session.unreadable-*.json"))
            if intact:
                if len(saved) != 1 or not saved[0]["asleep"] or backups:
                    raise RuntimeError("Compatibility reader lost a valid tab")
            elif saved or len(backups) != 1 or backups[0].read_bytes() != data:
                raise RuntimeError("Damaged session was partially restored or lost")
        finally:
            if workday.ask({"do": "census"})["pid"] == pid:
                os.kill(pid, signal.SIGTERM)
    print("Verified unknown-field fallback and byte-for-byte damaged session recovery")


def main(app):
    workday.configure_probe()
    original = fixture(workday.load["serve"]())
    first, saved = probe(app, json.dumps(original, separators=(",", ":")).encode(), original, 510)
    second, _ = probe(app, saved, original, 450)
    print(json.dumps(dict(first=first, saved=second)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("--recovery", action="store_true", help="Check compatibility and unreadable session handling")
    args = parser.parse_args()
    (recovery if args.recovery else main)(args.app.resolve(strict=True))
