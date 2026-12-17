"""Exercise real SwiftTerm PTYs in a disposable profile with a local synthetic job."""
import argparse
import json
import os
from pathlib import Path
import shlex
import signal
import socket
import sys
import tempfile
import time

import workday


def test_shell(folder):
    job = folder / "job.py"
    job.write_text(r'''
import os
from pathlib import Path
import time

tick = Path(__file__).with_name("tick-" + str(os.getpid()))
for i in range(1200):
    state = ("working", "blocked", "done", "error")[i // 10 % 4]
    print(f"\033]7501;state={state}:id=test\007\033]0;Local session {i}\007", end="")
    print(f"\033[36mchecked {i:04}\033[0m  " + "local changes " * 4, flush=True)
    tick.touch()
    time.sleep(.1)
''')
    shell = folder / "test-shell"
    shell.write_text("#!/bin/bash\nset -m\n" + shlex.join([sys.executable, "-I", str(job)]) + "\n")
    shell.chmod(0o700)
    return shell


COMMANDS = (("CLAUDE", "Claude Code"), ("codex.js", "Codex"), ("gemini", "Gemini"),
            ("agy", "Antigravity"), ("report", "bash report  end"))


def command_shell(folder):
    """No agent binaries or accounts. A shell waits for each label check."""
    lines = ["#!/bin/bash", "set -m", "cd " + shlex.quote(str(folder))]
    for index, (name, _) in enumerate(COMMANDS, 1):
        # OSC 8, a split plain URL, a repaint and an untrusted host.
        url = f"https://github.com/example/phantom-test/pull/{index}"
        payload = f"""while [ ! -f "$0.links" ]; do /bin/sleep 0.05; done
printf '\\033]8;;{url}/files?ignored=1\\033\\\\PR\\033]8;;\\033\\\\\\n'
printf 'https://github.com/example/phantom-test/pull/8'
/bin/sleep 0.05
printf '{index}\\n{url}#issuecomment-123\\nhttps://github.com.fake/o/r/pull/9\\n'
printf '\\033]7501;state=blocked:kind=permission\\007'
while [ ! -f "$0.next" ]; do /bin/sleep 0.05; done
printf '\\033]7501;state=clear\\007'
"""
        (folder / name).write_text(payload)
        lines.append(shlex.join(["/bin/bash", name, "", "/local/end"]))
    lines.append("read -r response")
    shell = folder / "command-shell"
    shell.write_text("\n".join(lines) + "\n")
    shell.chmod(0o700)
    return shell


def exercise_commands(folder):
    ask = workday.ask
    time.sleep(2)
    workspace = ask({"do": "space", "workspace": True})["current"]
    ask({"do": "flood", "urls": ["yab://terminal"]})
    tab, = [t["id"] for t in ask({"do": "tabs"})["tabs"] if t["url"].startswith("yab://terminal")]
    ask({"do": "select", "id": tab})

    def label():
        return next(t["label"] for t in ask({"do": "tabs"})["tabs"] if t["id"] == tab)

    links = set()
    for index, (name, expected) in enumerate(COMMANDS, 1):
        # Never log unexpected command text. Older builds can include
        # a process environment entry when an argument is empty.
        wait_for(lambda: label() == expected, f"Unexpected terminal label during {name}")
        if name == "agy":
            other = ask({"do": "space", "workspace": True})["current"]
        (folder / (name + ".links")).touch()
        wait_for(lambda: ask({"do": "space"})["asks"] == 1, f"Missing status during {name}")
        if name == "agy":
            assert ask({"do": "space"})["current"] == other
            assert not any(t["kept"] for t in ask({"do": "tabs"})["tabs"])
            ask({"do": "space", "to": workspace})
        if name != "report":
            links.update(f"https://github.com/example/phantom-test/pull/{number}" for number in (index, 80 + index))
        row = ask({"do": "tabs"})["tabs"]
        kept = [t for t in row if t["kept"]]
        assert [t["id"] for t in row if t["active"]] == [tab], f"Focus moved during {name}"
        assert len(kept) == len(links) and {t["url"] for t in kept} == links, f"Wrong PR tabs during {name}"
        assert all(t["asleep"] and t["pid"] == 0 and t["url"] == t["home"] for t in kept)
        (folder / (name + ".next")).touch()
        wait_for(lambda: ask({"do": "space"})["asks"] == 0, f"Uncleared status after {name}")
    wait_for(lambda: label() == folder.name, "Prompt label did not return to the current directory")
    return {"wrapped_agents": len(COMMANDS) - 1, "empty_argument_preserved": True, "prompt_restored": True,
            "sleeping_pr_tabs": len(links), "parked_workspace": True, "focus_preserved": True}


def wait_for(predicate, message):
    for _ in range(100):
        if predicate():
            return
        time.sleep(.1)
    raise RuntimeError(message)


def check_search():
    """Read live OSC titles twice through the field while the web tab stays active."""
    ask = workday.ask
    ask({"do": "box", "act": "search-suggest", "on": False})
    ask({"do": "box", "act": "l"})

    def titles():
        result = ask({"do": "ui", "typed": "local session"})
        labels = [name for name, url in zip(result["rows"], result["urls"]) if url.startswith("yab://terminal")]
        if not labels or not all(name.startswith("Local session ") for name in labels):
            raise RuntimeError(f"Expected live job titles, got {result['rows']}")
        return labels

    initial = titles()
    wait_for(lambda: titles() != initial, "Terminal search kept showing a stale title")
    ask({"do": "ui", "closeField": True})


def exercise_mirroring(folder, check_sleep=False):
    """Back can return to a live shell even while its tab displays a web page."""
    ask = workday.ask

    def windows():
        return {int(w.split()[0]) for w in ask({"do": "space"})["windows"]}

    def row(window):
        tabs = ask({"do": "tabs", "browserWindowNumber": window})["tabs"]
        return {tab["id"]: tab["url"] for tab in tabs}

    time.sleep(2)
    base = "http://127.0.0.1:" + str(workday.load["serve"]()) + "/heavy/"
    shell_page, ordinary = base + "from-shell", base + "sibling"
    original, = windows()
    ask({"do": "space", "today": True})
    ask({"do": "flood", "urls": ["yab://terminal"]})
    tab, = [key for key, url in row(original).items() if url.startswith("yab://terminal")]
    ask({"do": "select", "id": tab})
    wait_for(lambda: len(list(folder.glob("tick-*"))) == 1, "Shell did not start")
    tick, = folder.glob("tick-*")
    ask({"do": "go", "id": tab, "url": shell_page})
    wait_for(lambda: row(original).get(tab) == shell_page, "Shell tab did not navigate")
    ask({"do": "usage-open", "url": ordinary})
    if workday.load["settled"](15)["loading"]:
        raise RuntimeError("Web tabs did not settle")
    if check_sleep:
        sleep = ask({"do": "sleep", "id": tab, "browserWindowNumber": original})
        if sleep.get("asleep") is not False or sleep.get("said") != "terminal session":
            raise RuntimeError(f"Unexpected sleep decision for a tab with a shell behind it: {sleep}")
    ask({"do": "box", "act": "new-window"})
    wait_for(lambda: len(windows()) == 2, "No second window")
    other, = windows() - {original}
    wait_for(lambda: ordinary in row(other).values(), "Ordinary tab did not mirror")
    copies = row(other)
    ids = [key for key, url in copies.items() if url in (shell_page, ordinary)]
    ask({"do": "kept", "action": "close", "ids": ids, "browserWindowNumber": other})
    wait_for(lambda: ordinary not in row(original).values(), "Ordinary close did not propagate")
    time.sleep(1)
    before = tick.stat().st_mtime_ns
    time.sleep(1)
    live = tick.stat().st_mtime_ns > before
    present = row(original).get(tab) == shell_page
    if shell_page in copies.values() or not present or not live or list(folder.glob("tick-*")) != [tick]:
        raise RuntimeError(f"Shell page mirrored: {shell_page in copies.values()}, "
                           f"original tab present: {present}, original job live: {live}")
    if check_sleep:
        ask({"do": "select", "id": tab, "browserWindowNumber": original})
        ask({"do": "ui", "back": True, "browserWindowNumber": original})
        wait_for(lambda: row(original).get(tab, "").startswith("yab://terminal"), "Back lost the terminal page")
        before = tick.stat().st_mtime_ns
        time.sleep(.6)
        if tick.stat().st_mtime_ns <= before or list(folder.glob("tick-*")) != [tick]:
            raise RuntimeError("Back did not return to the original shell")
    return {"shell_tab_stayed_local": True, "ordinary_close_mirrored": True, "original_job_live": True,
            "checked_sleep_protection": check_sleep}


def exercise_pins(folder):
    """Sharing pins and receiving another window's changes must keep local shells."""
    ask = workday.ask

    def windows():
        return {int(w.split()[0]) for w in ask({"do": "space"})["windows"]}

    def pins(window):
        return {t["id"]: t["url"] for t in ask({"do": "tabs", "browserWindowNumber": window})["tabs"]
                if t["pinned"]}

    def ticks():
        return {f.name: f.stat().st_mtime_ns for f in folder.glob("tick-*")}

    time.sleep(2)
    original, = windows()
    ask({"do": "space", "on": True, "pins": "each"})
    wait_for(lambda: not ask({"do": "space"})["pinsShared"], "Pins did not become local")
    ask({"do": "flood", "urls": ["yab://terminal"] * 2})
    ids = [t["id"] for t in ask({"do": "tabs"})["tabs"] if t["url"].startswith("yab://terminal")]
    if len(ids) != 2:
        raise RuntimeError("Expected two test terminal tabs")
    for i, tab in enumerate(ids):
        ask({"do": "select", "id": tab})
        wait_for(lambda: len(ticks()) == i + 1, "Shell did not start")
    ask({"do": "kept", "action": "pin", "ids": ids})
    wait_for(lambda: set(ids) <= pins(original).keys(), "Test tabs did not pin")
    original_jobs = set(ticks())
    try:
        ask({"do": "space", "pins": "every"}, patience=10)
    except socket.timeout:
        before = ticks()
        time.sleep(1)
        after = ticks()
        live = sum(after.get(key, 0) > before[key] for key in original_jobs)
        raise RuntimeError(f"Sharing pins timed out with {live} of 2 original jobs still running") from None
    wait_for(lambda: ask({"do": "space"})["pinsShared"], "Pin sharing did not start")
    if not set(ids) <= pins(original).keys():
        raise RuntimeError("Turning on shared pins removed original terminal tabs")
    ask({"do": "box", "act": "new-window"})
    wait_for(lambda: len(windows()) == 2, "No second window")
    other, = windows() - {original}
    if any(url.startswith("yab://terminal") for url in pins(other).values()):
        raise RuntimeError("A second window created a copy of a live terminal")
    control = "http://127.0.0.1:" + str(workday.load["serve"]()) + "/heavy/pin"
    ask({"do": "flood", "urls": [control], "browserWindowNumber": other})
    page, = [t["id"] for t in ask({"do": "tabs", "browserWindowNumber": other})["tabs"] if t["url"] == control]
    ask({"do": "kept", "action": "pin", "ids": [page], "browserWindowNumber": other})
    wait_for(lambda: control in pins(original).values(), "Web pin did not propagate")
    before = ticks()
    time.sleep(1)
    after = ticks()
    if (not set(ids) <= pins(original).keys() or original_jobs != after.keys() or before.keys() != after.keys()
            or not all(after[key] > value for key, value in before.items())):
        raise RuntimeError("Shared pin refresh interrupted a shell")
    return {"local_terminal_pins": 2, "original_jobs_live": 2, "web_pin_shared": True}


def exercise(folder, count):
    ask = workday.ask

    def tabs():
        return ask({"do": "tabs"})["tabs"]

    def ticks():
        return {p.name: p.stat().st_mtime_ns for p in folder.glob("tick-*")}

    base = "http://127.0.0.1:" + str(workday.load["serve"]())
    time.sleep(2)
    ask({"do": "space", "on": False})
    space = ask({"do": "space", "workspace": True})
    name = space["current"]
    if name in space["turn"] or space["pages"][-2:] != ["Terminal", name]:
        raise RuntimeError("Workspace missing from terminal navigation")
    ask({"do": "flood", "urls": ["yab://terminal"] * count})
    ids = [tab["id"] for tab in tabs() if tab["url"].startswith("yab://terminal")]
    if len(ids) != count:
        raise RuntimeError(f"Expected {count} terminal tabs, got {len(ids)}")
    jobs = {}
    for i, tab in enumerate(ids):
        ask({"do": "select", "id": tab})
        wait_for(lambda: len(ticks()) == i + 1, f"Could not start test session {i + 1}")
        new = set(ticks()) - set(jobs.values())
        if len(new) != 1:
            raise RuntimeError("Each terminal tab must own exactly one test job")
        jobs[tab] = new.pop()
    # With ordinary Spaces off, closing the workspace on the right used
    # to queue a trip Home that also closed every parked shell.
    sibling = ask({"do": "space", "workspace": True})
    if sibling["pages"][-2:] != [name, sibling["current"]]:
        raise RuntimeError("Temporary workspace was not next to the running sessions")
    try:
        closed = ask({"do": "space", "delete": sibling["current"]}, patience=10)
    except socket.timeout:
        # Inspect the original jobs even when the old build fails to reply.
        closed = None
    before_close_check = ticks()
    time.sleep(1)
    still_running = ticks()
    selected = ask({"do": "space"})["current"]
    surviving = {tab["id"] for tab in tabs()}
    active_jobs = {key for key in before_close_check if still_running.get(key, 0) > before_close_check[key]}
    if (closed is None or closed["current"] != name or sibling["current"] in closed["pages"]
            or selected != name or not set(ids) <= surviving
            or active_jobs != set(jobs.values()) or set(still_running) != active_jobs):
        raise RuntimeError(f"Expected {name} after closing its neighbor, got {selected}, "
                           f"{len(set(ids) & surviving)} original tabs and {len(active_jobs)} live jobs, "
                           f"close replied: {closed is not None}")
    web = ask({"do": "usage-open", "url": base + "/heavy/front"})["id"]
    if workday.load["settled"](15)["loading"]:
        raise RuntimeError("Web tab did not settle")
    wait_for(lambda: ask({"do": "space"})["asks"] == 1, "No workspace reported a blocked job")
    before = ticks()
    check_search()
    urls = [base + "/heavy/" + str(i) for i in range(96)]
    ask({"do": "flood", "urls": urls, "asleep": True})
    pages = [tab["id"] for tab in tabs() if tab["url"] in urls]
    if len(pages) != len(urls):
        raise RuntimeError("Restored tabs missing")
    ask({"do": "kept", "action": "to-place", "ids": [ids[-1]], "at": 0})
    ask({"do": "kept", "action": "close", "ids": pages})
    remaining = {tab["id"] for tab in tabs()}
    if set(pages) & remaining or not (set(ids) | {web}) <= remaining:
        raise RuntimeError("Wrong survivors after bulk close")
    for tab in reversed(ids):
        ask({"do": "select", "id": tab})
        time.sleep(.1)
    ask({"do": "select", "id": web})
    # Exercise both age-based cleanup and the user's Clear command. Each
    # has its own sleeping web pages so a skipped cleanup cannot pass.
    expected_tabs = set(ids) | {web}
    for phase, request in (("aged", {"do": "tidy", "hours": 48}),
                           ("clear", {"do": "kept", "action": "tidy"})):
        urls = [base + "/heavy/" + phase + str(i) for i in range(2)]
        ask({"do": "flood", "urls": urls, "asleep": True})
        controls = {tab["id"] for tab in tabs() if tab["url"] in urls and tab["asleep"]}
        if len(controls) != len(urls):
            raise RuntimeError(f"Missing {phase} cleanup fixtures")
        ask(request)
        wait_for(lambda: controls.isdisjoint(tab["id"] for tab in tabs()), f"{phase} cleanup did not run")
        if not expected_tabs.issubset(tab["id"] for tab in tabs()):
            raise RuntimeError(f"{phase} cleanup removed a shell or the active page")
    time.sleep(3)
    after = ticks()
    if before.keys() != after.keys() or any(after[key] <= value for key, value in before.items()):
        raise RuntimeError("A shell was restarted or stopped reporting")
    ask({"do": "kept", "action": "close", "ids": [ids[0], ids[1]]})
    wait_for(lambda: len(set(ids) & {tab["id"] for tab in tabs()}) == count - 2,
             "Two terminal tabs did not close")
    time.sleep(2)
    earlier = ticks()
    time.sleep(1)
    later = ticks()
    expected = {jobs[tab] for tab in ids[2:]}
    live = len(expected)
    if set(later) != set(jobs.values()) or set(earlier) != set(later):
        raise RuntimeError("Closing tabs changed job identities")
    if {key for key in later if later[key] > earlier[key]} != expected:
        raise RuntimeError("Closing two terminals stopped the wrong jobs")
    # A pair should follow both running shells through an extra window.
    ask({"do": "select", "id": ids[2]})
    pair = ask({"do": "split", "act": "with", "id": ids[3]})["pairs"]
    if len(pair) != 1:
        raise RuntimeError("Could not create terminal split")
    # File one side. Its partner must move too. Both must stay the same
    # live tabs through pinning, unpinning and a change of terminal width.
    def check_pair(kept, pinned, name=""):
        members = [t for t in tabs() if t["id"] in ids[2:4]]
        if (len(members) != 2 or any(t["kept"] != kept or t["pinned"] != pinned or t["folder"] != name
                                    for t in members) or ask({"do": "split"})["pairs"] != pair):
            raise RuntimeError(f"Terminal split changed during folder or pin move ({kept=}, {pinned=})")

    ask({"do": "kept", "action": "folder", "ids": [ids[2]], "name": "Test jobs"})
    check_pair(True, False, "Test jobs")
    ask({"do": "kept", "action": "release", "ids": [ids[3]]})
    check_pair(False, False)
    ask({"do": "split", "act": "pinpair", "id": ids[2]})
    check_pair(False, True)
    sizes = []
    for width, height in [(910, 670), (1240, 810)]:
        sizes.append(ask({"do": "resize", "width": width, "height": height, "steps": 4})["size"])
    if sizes[0] == sizes[1]:
        raise RuntimeError("Terminal test window did not change size")
    ask({"do": "split", "act": "unpinpair", "id": ids[3]})
    check_pair(False, False)
    detached = ask({"do": "space", "popout": True})
    if len(detached["windows"]) != 2 or not any(f"{name}: {live}" in w for w in detached["windows"]):
        raise RuntimeError(f"Terminal transfer failed: {detached['windows']}")
    time.sleep(1)
    ask({"do": "space", "popin": True})
    wait_for(lambda: len(ask({"do": "space"})["windows"]) == 1, "Second window did not close")
    ask({"do": "space", "to": name})
    returned = {tab["id"] for tab in tabs()}
    if not (set(ids[2:]) | {web}) <= returned:
        raise RuntimeError("Workspace did not recover the original tabs")
    if ask({"do": "split"})["pairs"] != pair:
        raise RuntimeError("Split pair changed during window transfer")
    now = ticks()
    time.sleep(1)
    final = ticks()
    if set(later) != set(final) or {k for k in now if final[k] > now[k]} != expected:
        raise RuntimeError("Window transfer restarted or stopped a job")
    return {"workspace_close_preserved_jobs": True, "live_title_search": True, "workspace_round_trip": True, "split_preserved": True, "blocked_job_reported": True, "terminals": count, "web_tabs_closed": len(pages), "restarted": 0,
            "cleanup_preserved_jobs": True, "cleanup_web_tabs_closed": 4,
            "folder_and_pin_round_trip": True, "live_resize": True,
            "terminals_closed": 2, "original_jobs_still_updating": live}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("--count", type=int, choices=range(4, 33), default=16)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--mirroring", action="store_true", help="Check a shell behind a web page in two windows")
    mode.add_argument("--sleep", action="store_true", help="Also request sleep for the web page covering a running shell")
    mode.add_argument("--commands", action="store_true", help="Check foreground commands, agents and prompt transitions")
    mode.add_argument("--pins", action="store_true", help="Check terminal pins across windows")
    args = parser.parse_args()
    workday.configure_probe()
    with tempfile.TemporaryDirectory(prefix="phantom-pty-") as path:
        folder = Path(path)
        shell = command_shell(folder) if args.commands else test_shell(folder)
        pid = workday.start_app(args.app.resolve(strict=True), shell, False, None)
        try:
            if args.commands:
                result = exercise_commands(folder)
            elif args.pins:
                result = exercise_pins(folder)
            elif args.mirroring or args.sleep:
                result = exercise_mirroring(folder, check_sleep=args.sleep)
            else:
                result = exercise(folder, args.count)
            print(json.dumps(result))
        finally:
            if Path(workday.load["SOCK"]).exists() and workday.ask({"do": "census"})["pid"] == pid:
                os.kill(pid, signal.SIGTERM)


if __name__ == "__main__":
    main()
