"""Check preview ownership, byte limits, reuse, pressure and clearing on local WebKit pages."""
import argparse
import json
import os
from pathlib import Path
import signal
import subprocess
import time

import render
import workday


def settled():
    end = time.monotonic() + 8
    last = None
    while time.monotonic() < end:
        state = workday.ask({"do": "stills"})
        owners = state["owners"]
        ids = [o["id"] for o in owners]
        if len(set(ids)) != len(ids) or state["count"] != len(ids):
            raise RuntimeError("Preview owners were lost or duplicated")
        if not any(o["showing"] for o in owners) and state["bytes"] <= state["budget"]:
            fingerprint = (ids, state["bytes"], state["captures"])
            if last == fingerprint:
                return state
            last = fingerprint
        else:
            last = None
        time.sleep(.2)
    raise RuntimeError("Cache failed to settle under its byte budget")


def exercise(base):
    ask = workday.ask
    time.sleep(4)
    urls = [f"{base}/heavy/{i}" for i in range(20)]
    cold = [f"{base}/heavy/cold-{i}" for i in range(192)]
    ask({"do": "flood", "urls": cold, "asleep": True})
    ask({"do": "flood", "urls": urls})
    if workday.load["settled"](20)["loading"]:
        raise RuntimeError("Background pages did not load")
    tabs = [t for t in ask({"do": "tabs"})["tabs"] if t["url"] in urls]
    if len(tabs) != len(urls):
        raise RuntimeError("A live page was lost")
    ask({"do": "select", "id": tabs[0]["id"]})
    ask({"do": "usage-background", "hide": False})
    time.sleep(1)
    if ask({"do": "eval", "id": tabs[0]["id"], "js": "document.hidden"})["value"]:
        raise RuntimeError("The test page is hidden")
    ask({"do": "stills", "on": True, "forget": True, "reset": True})
    render.switches(tabs[1:])
    full = settled()
    if full["budget"] != 96 << 20 or not full["reduced"] or full["failed"]:
        raise RuntimeError(f"Expected reduced frames in a 96 MiB cache: {full}")
    by_id = {t["id"]: t for t in tabs}
    if not all(o["id"] in by_id for o in full["owners"]):
        raise RuntimeError("Unrelated preview in the test window")
    # A page can hold its own newest frame while in front. Choose the
    # most recent alternative to keep the reuse check independent of size.
    target = next(by_id[o["id"]] for o in full["owners"] if o["id"] != tabs[-1]["id"])
    if not render.switches([target])[0]["still"]:
        raise RuntimeError("Recently retained preview was unavailable")
    settled()
    warning = ask({"do": "stills", "pressure": 2})
    if warning["count"] != 2:
        raise RuntimeError(f"Warning did not keep the latest two frames: {warning['count']}")
    critical = ask({"do": "stills", "pressure": 4})
    if critical["count"] or critical["bytes"]:
        raise RuntimeError("Critical pressure left invisible previews behind")
    # A new capture must remain possible after cancellation. The dropped
    # destination must wait for its own live reveal on this first visit.
    if render.switches([tabs[-1]])[0]["still"]:
        raise RuntimeError("A retired preview was reused")
    next_state = settled()
    if target["id"] not in {o["id"] for o in next_state["owners"]}:
        raise RuntimeError("Captures did not resume after critical pressure")
    ask({"do": "stills", "on": False})
    if settled()["count"]:
        raise RuntimeError("A late callback filled the disabled cache")
    remaining = ask({"do": "tabs"})["tabs"]
    if sorted(t["url"] for t in remaining if t["asleep"]) != sorted(cold):
        raise RuntimeError("Preview requests changed which tabs were asleep")
    return dict(first_visits=len(tabs), retained=full["count"], reduced=full["reduced"],
                bytes=full["bytes"], budget=full["budget"], hit_on_return=True,
                warning=warning["count"], critical=critical["count"], captured_again=True,
                restored_asleep=len(cold))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    args = parser.parse_args()
    workday.configure_probe()
    port = workday.load["serve"]()
    subprocess.run(["defaults", "write", workday.load["SUITE"], "stills.mb", "-int", "96"], check=True)
    pid = workday.start_app(args.app.resolve(strict=True), "/usr/bin/false", False, None)
    try:
        print(json.dumps(exercise(f"http://127.0.0.1:{port}")))
    finally:
        if Path(workday.load["SOCK"]).exists() and workday.ask({"do": "census"})["pid"] == pid:
            os.kill(pid, signal.SIGTERM)


if __name__ == "__main__":
    main()
