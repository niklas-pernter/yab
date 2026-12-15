// Link this fixture against each build's SwiftTerm.o and compare stdout.
// Feed byte slices with nonzero starting indices, splitting UTF-8, CSI and
// OSC sequences. Exercise line reuse, alternate screens, trim and reflow.
import Foundation
import SwiftTerm

final class Sink: TerminalDelegate {
    func send(source: Terminal, data: ArraySlice<UInt8>) {}

    // The app retains the most recent published snapshot across writes.
    var latest: [TerminalProgramStatus] = []
    var events = 0
    func programStatusChanged(source: Terminal, records: [TerminalProgramStatus]) {
        latest = records
        events += 1
    }
}

let sink = Sink()
if CommandLine.arguments.contains("--measure") {
    func measure(_ name: String, records: [String], verify: (Terminal) -> Bool) {
        let payload = records.flatMap { Array($0.utf8) }
        var samples: [Double] = []
        for iteration in 0..<10 {
            let session = Terminal(delegate: sink, options: TerminalOptions(cols: 100, rows: 24, scrollback: 512))
            let begin = DispatchTime.now().uptimeNanoseconds
            for start in stride(from: 0, to: payload.count, by: 4096) {
                session.feed(buffer: payload[start..<min(payload.count, start + 4096)])
            }
            let elapsed = DispatchTime.now().uptimeNanoseconds - begin
            precondition(verify(session))
            if iteration != 0 { samples.append(Double(elapsed) / 1_000_000) }
        }
        print(name, records.count, "records", payload.count, "bytes", samples.sorted()[4], "ms")
    }
    measure("redraw", records: (0..<8192).map { i in
        "\u{1b}[\(1 + i % 20);1H\u{1b}[2K\u{1b}[38;2;56;189;248mjob \(i)\u{1b}[0m\u{1b}[25Gwaiting"
    }) { String(decoding: $0.getBufferAsData(encoding: .utf8), as: UTF8.self).contains("job 8191") }
    measure("status", records: (0..<4096).map { i in
        "\u{1b}]7501;state=working:id=job/\(i % 16):app=agent:progress=\(i % 101):title=QnVpbGQ=:msg=V29ya2luZw==\u{7}"
    }) { $0.programStatus(id: "job/15")?.progress == 4095 % 101 && $0.programStatusRecords.count == 16 }
    measure("single", records: (0..<4096).map { i in
        "\u{1b}]7501;state=working:progress=\(i % 101):app=agent\u{7}"
    }) { $0.programStatusRecords.count == 1 && $0.programStatus()?.progress == 4095 % 101 }
    measure("nested", records: (0..<4096).map { i in
        if i.isMultiple(of: 128) { return "\u{1b}]7501;state=working:app=agent\(i)\u{7}" }
        return "\u{1b}]7501;state=working:id=run/group/\(i % 64):progress=\(i % 101)\u{7}"
    }) { $0.programStatusRecords.count == 65 && $0.programStatus(id: "run/group/63")?.effectiveApp == "agent3968" }
    exit(0)
}

let terminal = Terminal(delegate: sink, options: TerminalOptions(cols: 91, rows: 18, scrollback: 256))
func capture(_ tag: String) {
    let data = terminal.getBufferAsData(encoding: .utf8)
    precondition(!data.isEmpty)
    print(tag, data.count)
    print(data.base64EncodedString())
}

let line = String(repeating: "compiling a local dependency ", count: 3)
var bytes: [UInt8] = []
for i in 0..<2_048 {
    let title = "\u{1b}]0;Local process \(i) \(line)\u{7}"
    let output = "\u{1b}[36mjob \(i)\u{1b}[0m \(line) \(i) 🧰 中文 e\u{301}\r\n"
    bytes.append(contentsOf: (title + output).utf8)
}
var position = 0
var chunk = 1
while position < bytes.count {
    let end = min(position + chunk, bytes.count)
    terminal.feed(buffer: bytes[position..<end])
    position = end
    chunk = (chunk * 17 + 13) % 263 + 1
}
let retained = String(decoding: terminal.getBufferAsData(encoding: .utf8), as: UTF8.self)
precondition(retained.contains("job 2047") && !retained.contains("job 0 "))
capture("scrollback")
terminal.feed(text: "\u{1b}[?1049h\u{1b}[2J\u{1b}[2;10Heditor ✓")
capture("alternate")
terminal.feed(text: "\u{1b}[?1049l")
capture("restored")
terminal.changeScrollback(32)
terminal.resize(cols: 48, rows: 12)
capture("trimmed")
terminal.resize(cols: 123, rows: 24)
terminal.feed(text: "\u{1b}[3Jright\rleft\u{1b}[K")
capture("cleared")

// A single complete command takes the native path. Every possible cut
// also runs through the streaming path, including separators and prefixes.
let commands = [
    "1;2H", "5;16H", "?25l", "?25h", "2A", "7C", "0K", "3D", "4G", "2J",
    "0;1;3;4;31m", "0;38:2::90:60:240;48;5;127m", "0;38;2;12;34;56m",
    "999999999999999999C", ":1m", "4:3m", "2 q", "1;;4m", "1;2\u{08}m",
    String(repeating: "0;", count: 23) + "1m",
    String(repeating: "0;", count: 24) + "1m"
]
let fixture = Terminal(delegate: sink, options: TerminalOptions(cols: 40, rows: 8, scrollback: 12))
var runs = 0
for command in commands {
    let bytes = Array(("\u{1b}[" + command).utf8)
    for cut in 0...bytes.count {
        fixture.feed(text: "\u{1b}[0m\u{1b}[2J\u{1b}[2;3H")
        if cut > 0 { fixture.feed(buffer: bytes[..<cut]) }
        if cut < bytes.count { fixture.feed(buffer: bytes[cut...]) }
        let cursor = fixture.getCursorLocation()
        fixture.feed(text: "X")
        let attrs = fixture.getCharData(col: min(39, cursor.x), row: min(7, cursor.y))?.attribute
        print("frame", runs, cursor.x, cursor.y, String(describing: attrs))
        print(fixture.getBufferAsData(encoding: .utf8).base64EncodedString())
        runs += 1
    }
}
print("frames", runs)

let title = Data("Deploy 🧰".utf8).base64EncodedString()
let reports = [
    "state=working:app=fixture:progress=31",
    "state=blocked:id=job/one:kind=permission:title=\(title):msg=SGVsbG8=:progress=100",
    "id=job/two:state=working:progress=001:msg=8J+ngA",
    "state=idle:id=job/three:title=:app=tool",
    "id=job/one:state=done:msg=QQ=:msg=QQ",
    "state=error:id=job/one:title=AP8=",
    "id=/bad:state=clear", "id=bad//id:state=clear", "state=clear:id=",
    "state=done:id=job/two:kind=permission:progress=27",
    "state=blocked:id=job/four:kind=auth:progress=101",
    "state=working:id=job/five:progress=99:state=blocked:kind=question",
    "id=job/one:state=clear", "state=error:id=job/four:msg=ZXJyb3I",
    "state=working:id=job/six:app=invalid,name", "state=clear"
]
for (i, report) in reports.enumerated() {
    let ending = i.isMultiple(of: 2) ? "\u{7}" : "\u{1b}\\"
    let bytes = Array(("\u{1b}]7501;" + report + ending).utf8)
    let cut = (i * 7) % bytes.count
    fixture.feed(buffer: bytes[..<cut])
    fixture.feed(buffer: bytes[cut...])
    if i == 1 {
        let record = fixture.programStatus(id: "job/one")
        precondition(record?.title == "Deploy 🧰" && record?.message == "Hello")
        precondition(record?.progress == 100 && record?.effectiveApp == "fixture")
    }
    for record in fixture.programStatusRecords.sorted(by: { $0.id < $1.id }) {
        print("status", i, record.id, record.state.rawValue, record.kind?.rawValue ?? "-",
              record.progress ?? -1, record.app ?? "-", record.effectiveApp ?? "-",
              record.title ?? "-", record.message ?? "-")
    }
}
print("reports", reports.count)

// Compare every published record in update order, including inherited names.
// A retained snapshot must keep its original values after the next change.
let tree = Terminal(delegate: sink, options: TerminalOptions(cols: 80, rows: 12, scrollback: 4))
let startEvents = sink.events
var checkpoints = 0
func verifyTree() {
    let rows = tree.programStatusRecords
    precondition(rows == sink.latest && rows.count <= 256)
    print("change", sink.events - startEvents, rows.count)
    for item in rows {
        print(item.id, item.state.rawValue, item.app ?? "-", item.effectiveApp ?? "-", item.progress ?? -1)
    }
    checkpoints += 1
}
func update(_ report: String) {
    let bytes = Array(("\u{1b}]7501;" + report + "\u{7}").utf8)
    let cut = (checkpoints * 13) % bytes.count
    tree.feed(buffer: bytes[..<cut])
    tree.feed(buffer: bytes[cut...])
    verifyTree()
}
update("state=idle:app=root")
update("state=done:id=job/1/step/a")
update("state=error:id=job/10/step")
let kept = tree.programStatusRecords
update("state=working:id=job:app=builder")
update("state=blocked:id=job/1:app=agent")
precondition(tree.programStatus(id: "job/1/step/a")?.effectiveApp == "agent")
update("state=working:id=job/1:app=other")
update("state=idle:id=job/1")
precondition(tree.programStatus(id: "job/1/step/a")?.effectiveApp == "builder")
tree.programStatusProcessExited()
verifyTree()
precondition(tree.programStatus(id: "job/1/step/a")?.effectiveApp == "root")
update("state=clear:id=job/1")
precondition(tree.programStatus(id: "job/10/step") != nil && tree.programStatus(id: "job/1/step/a") == nil)
update("state=clear:id=job//10")
update("state=blocked:id=K:app=tool")
tree.clearProgramStatus(id: "\u{212a}")
verifyTree()
precondition(tree.programStatus(id: "K") == nil)
tree.clearProgramStatus()
verifyTree()
precondition(kept.map(\.effectiveApp) == ["root", "root", "root"])

update("state=working:app=parent")
for i in 0..<255 { update("state=done:id=branch/\(i)") }
precondition(tree.programStatusRecords.count == 256)
update("state=done:id=branch/0")
precondition(tree.programStatusRecords.last?.id == "branch/0")
update("state=blocked:id=new")
precondition(tree.programStatus() == nil && tree.programStatus(id: "branch/0")?.effectiveApp == nil)
update("state=working:id=branch:app=late")
precondition(tree.programStatus(id: "branch/1") == nil && tree.programStatus(id: "branch/0")?.effectiveApp == "late")
tree.clearProgramStatus(id: "branch")
verifyTree()
precondition(tree.programStatusRecords.map(\.id) == ["new"])
tree.programStatusProcessExited()
verifyTree()
precondition(tree.programStatusRecords.isEmpty && kept.count == 3)
print("checkpoints", checkpoints)
