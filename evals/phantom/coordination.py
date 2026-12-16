"""Exercise native WebKit extension notifications and downloads in an isolated profile."""
import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import signal
import tempfile
from threading import Event, Thread
import time

import workday


def wait_for(read, ready, message):
    end = time.monotonic() + 20
    while True:
        state = read()
        if ready(state):
            return state
        if time.monotonic() > end:
            raise RuntimeError(f"{message}: {state!r}")
        time.sleep(.1)


def fixture(done, burst):
    blobs = {f"/sample-{i}.bin": bytes([65 + i]) * (524288 * (i + 1)) for i in range(3)}

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):
            data = blobs["/sample-0.bin"] if self.path == "/cancel.bin" else blobs.get(self.path)
            if data is None:
                self.send_response(200)
                self.send_header("Content-Type", "text/html")
                self.end_headers()
                self.wfile.write(b"<title>Phantom test</title><p>Ready</p>")
                return
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Disposition", f'attachment; filename="{self.path[1:]}"')
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            # Hold each file at 25% until the test has read the real Dock bar.
            cut = len(data) // 4
            try:
                self.wfile.write(data[:8192])
                self.wfile.flush()
                time.sleep(.6)
                last = cut - 32768
                self.wfile.write(data[8192:last])
                self.wfile.flush()
                time.sleep(.015 if burst else .35)
                self.wfile.write(data[last:cut])
                self.wfile.flush()
                if done.wait(35):
                    self.wfile.write(data[cut:])
            except (ConnectionResetError, BrokenPipeError):
                pass

    return ThreadingHTTPServer(("127.0.0.1", 0), Handler), blobs


def extension(folder, base, count, destination, blobs, done):
    ask = workday.ask
    name = "Phantom local tab observer"
    manifest = dict(manifest_version=3, name=name, version="1.0", permissions=["tabs", "downloads"])
    (folder / "manifest.json").write_text(json.dumps(manifest))
    (folder / "observer.html").write_text('<title>Observer</title><script src="observer.js"></script>')
    (folder / "observer.js").write_text("""
const seen = {created: [], updated: [], activated: [], removed: []};
browser.tabs.onCreated.addListener(tab => seen.created.push(tab.id));
browser.tabs.onUpdated.addListener((id, changes) => seen.updated.push([id, Object.keys(changes)]));
browser.tabs.onActivated.addListener(info => seen.activated.push(info.tabId));
browser.tabs.onRemoved.addListener(id => seen.removed.push(id));
window.events = seen;
window.transfers = [];
chrome.downloads.onCreated.addListener(item => transfers.push([item.id, 'created', item.url]));
chrome.downloads.onChanged.addListener(change => {
    if (change.state) transfers.push([change.id, change.state.current, change.error?.current || '']);
});
""")
    ask({"do": "ext-folder", "path": str(folder), "yes": True})

    def loaded():
        return [i["id"] for i in ask({"do": "extensions"})["extensions"] if i["name"] == name and i["loaded"]]

    key = wait_for(loaded, bool, "Test extension did not load")[0]
    observer = ask({"do": "ext-page", "id": key, "path": "observer.html"})["id"]

    def evaluate(js):
        reply = ask({"do": "eval", "id": observer, "js": js})
        if "error" in reply:
            raise RuntimeError(reply["error"])
        return reply["value"]

    def events():
        return json.loads(evaluate("JSON.stringify(window.events || null)"))

    def query():
        evaluate("window.result = null; browser.tabs.query({}).then(rows => "
                 "window.result = rows.map(t => [t.id, t.url])); true")
        return wait_for(lambda: evaluate("window.result"), lambda result: result is not None, "No tab query result")

    try:
        wait_for(events, bool, "Extension event listeners did not start")
        prefix = base + "/sleeping/"
        sleeping = {prefix + str(i) for i in range(count)}
        ask({"do": "flood", "urls": sorted(sleeping), "asleep": True})
        wait_for(events, lambda s: len(s["created"]) >= count, "Sleeping tabs missing from extension")
        initial = [(i, url) for i, url in query() if url and url.startswith(prefix)]
        if {url for _, url in initial} != sleeping or len(initial) != count or len(dict(initial)) != count:
            raise RuntimeError("A sleeping tab lost its URL or unique extension identity")
        # The observer is a bench tab. A normal foreground page gives
        # close a live destination instead of selecting a sleeping neighbor.
        returning = ask({"do": "usage-open", "url": base + "/return", "foreground": True})["id"]
        wait_for(lambda: workday.load["settled"](10), lambda state: not state["loading"], "Return page did not load")
        time.sleep(.2)
        target = ask({"do": "usage-open", "url": base + "/observed", "foreground": True})["id"]
        wait_for(lambda: workday.load["settled"](10), lambda state: not state["loading"], "Page did not load")
        ask({"do": "eval", "id": target, "js": "document.title = 'Observed change'"})
        matches = [i for i, url in query() if url == base + "/observed"]
        if len(matches) != 1:
            raise RuntimeError(f"Unexpected matching IDs: {matches}")
        tab = matches[0]
        state = wait_for(events, lambda s: tab in s["activated"] and
                         any(i == tab and "title" in keys for i, keys in s["updated"]),
                         "Missing native activation or title update")
        if state["created"].count(tab) != 1 or tab in state["removed"]:
            raise RuntimeError(f"Unexpected open notifications: {state}")
        ask({"do": "usage-close", "id": target})
        state = wait_for(events, lambda s: tab in s["removed"], "Missing native removal")
        if state["removed"].count(tab) != 1:
            raise RuntimeError(f"Duplicate removals: {state}")
        final = [(i, url) for i, url in query() if url and url.startswith(prefix)]
        tabs = ask({"do": "tabs"})["tabs"]
        if [t["id"] for t in tabs if t["active"]] != [returning]:
            raise RuntimeError("Closing the test page did not return to the live tab")
        asleep = {t["url"] for t in tabs if t["asleep"]}
        if sorted(initial) != sorted(final) or not sleeping.issubset(asleep):
            active = [t["url"] for t in ask({"do": "tabs"})["tabs"] if t["active"]]
            raise RuntimeError(f"Unexpected tab state: {len(set(initial) - set(final))} missing IDs, "
                               f"{len(sleeping - asleep)} woke, active={active}")
        print(json.dumps(dict(sleeping_ids=count, opened=1, activated=True, title_updated=True, closed=1)), flush=True)
        result = downloads(destination, base, blobs, done)
        changes = wait_for(lambda: json.loads(evaluate("JSON.stringify(window.transfers)")),
                           lambda rows: len(rows) >= 2 * (len(blobs) + 1), "Download event stream incomplete")
        expected = {base + path: ["complete", ""] for path in blobs}
        expected[base + "/cancel.bin"] = ["interrupted", "USER_CANCELED"]
        by_id = {}
        for index, state, detail in changes:
            by_id.setdefault(index, []).append([state, detail])
        for stream in by_id.values():
            if len(stream) != 2 or stream[0][0] != "created" or expected.pop(stream[0][1], None) != stream[1]:
                raise RuntimeError(f"Unexpected download notification sequence: {stream}")
        if expected:
            raise RuntimeError(f"Missing download notifications for {list(expected)}")
        return dict(result, extension_events=len(changes))
    finally:
        ask({"do": "close", "id": observer})
        ask({"do": "ext-remove", "id": key})


def downloads(folder, base, blobs, done):
    ask = workday.ask
    settings = ask({"do": "tidy-settings", "directory": str(folder), "askWhere": False, "downloads": False})
    if Path(settings["directory"]).resolve() != folder.resolve():
        raise RuntimeError("Download directory is outside the disposable profile")
    for path in blobs:
        ask({"do": "usage-open", "url": base + path, "foreground": True})

    def status():
        data = ask({"do": "hoard"})
        return {key: data[key] for key in ("fetches", "failed", "kept", "dock")}

    partial = wait_for(status, lambda s: s["fetches"] == len(blobs) and s["dock"]["bar"] and
                       s["dock"]["fraction"] == .25, "Incomplete simultaneous progress")
    if any((folder / path[1:]).exists() for path in blobs):
        raise RuntimeError("A download was published before its final bytes")
    done.set()
    wait_for(status, lambda s: s["fetches"] == 0 and s["kept"] == len(blobs) and not s["dock"]["bar"],
             "Downloads failed to finish or Dock remained active")
    for path, content in blobs.items():
        if (folder / path[1:]).read_bytes() != content:
            raise RuntimeError(f"Final file contents differ for {path}")
    # With all three complete, stop a fourth transfer while bytes are
    # still pending. A late response must not republish its file or bar.
    done.clear()
    ask({"do": "usage-open", "url": base + "/cancel.bin", "foreground": True})
    wait_for(status, lambda s: s["fetches"] == 1 and s["dock"]["fraction"] == .25, "No cancellable progress")
    ask({"do": "hoard", "stop": True})
    done.set()
    wait_for(status, lambda s: not s["fetches"] and not s["dock"]["bar"] and not list(folder.glob("*.yabdownload")),
             "Cancel left a live transfer, Dock bar or partial file")
    time.sleep(.35)
    final = status()
    if final["kept"] != len(blobs) or final["fetches"] or final["dock"]["bar"] or (folder / "cancel.bin").exists():
        raise RuntimeError("A late callback revived a canceled download")
    return dict(simultaneous=partial["fetches"], fraction=partial["dock"]["fraction"], canceled=1,
                verified_bytes=sum(map(len, blobs.values())), dock_cleared=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("--sleeping", type=int, default=256)
    parser.add_argument("--burst", action="store_true", help="Send the final 32 KiB just 15 ms after the preceding write.")
    args = parser.parse_args()
    if args.sleeping < 0:
        parser.error("--sleeping must be nonnegative")
    workday.configure_probe()
    done = Event()
    server, blobs = fixture(done, args.burst)
    base = f"http://127.0.0.1:{server.server_port}"
    with tempfile.TemporaryDirectory(prefix="phantom-coordination-") as temp, server:
        folder = Path(temp)
        add_on, destination = folder / "extension", folder / "downloads"
        add_on.mkdir()
        destination.mkdir()
        pid = workday.start_app(args.app.resolve(strict=True), "/usr/bin/false", False, None)
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            print(json.dumps(extension(add_on, base, args.sleeping, destination, blobs, done)), flush=True)
        finally:
            done.set()
            server.shutdown()
            if Path(workday.load["SOCK"]).exists() and workday.ask({"do": "census"})["pid"] == pid:
                os.kill(pid, signal.SIGTERM)


if __name__ == "__main__":
    main()
