// Link this fixture against each build's SwiftTerm.o and compare stdout.
// Feed byte slices with nonzero starting indices, splitting UTF-8, CSI and
// OSC sequences. Exercise line reuse, alternate screens, trim and reflow.
import Foundation
import SwiftTerm

final class Sink: TerminalDelegate {
    var replies: [UInt8] = []
    func send(source: Terminal, data: ArraySlice<UInt8>) { replies.append(contentsOf: data) }

    // The app retains the most recent published snapshot across writes.
    var latest: [TerminalProgramStatus] = []
    var events = 0
    func programStatusChanged(source: Terminal, records: [TerminalProgramStatus]) {
        latest = records
        events += 1
    }
}

let sink = Sink()
let measureErase = CommandLine.arguments.contains("--erase")
let measureScreen = CommandLine.arguments.contains("--screen") || measureErase
let measureResize = CommandLine.arguments.contains("--resize")
let measureScroll = CommandLine.arguments.contains("--scroll")
if measureScreen || measureResize || measureScroll || CommandLine.arguments.contains("--grid") {
    let paired = CommandLine.arguments.contains("--paired")
    func cpu() -> UInt64 {
        var t = timespec()
        precondition(clock_gettime(CLOCK_THREAD_CPUTIME_ID, &t) == 0)
        return UInt64(t.tv_sec) * 1_000_000_000 + UInt64(t.tv_nsec)
    }
    func gridCost(_ name: String, _ record: String, resize: Bool = false) {
        let payload = Array((String(repeating: record + "\r\n", count: measureScreen ? 2048 : 8192) + "end of output").utf8)
        var samples: [Double] = []
        for iteration in 0..<(paired ? 26 : 10) {
            if paired && readLine() == nil { exit(0) }
            let session = Terminal(delegate: sink, options: TerminalOptions(cols: 100, rows: 24, scrollback: 4096))
            if name == "footer" {
                session.feed(text: "\u{1b}[24;1Hfixed footer\u{1b}[1;18r")
            }
            func feed() {
                for start in stride(from: 0, to: payload.count, by: 4096) {
                    session.feed(buffer: payload[start..<min(start + 4096, payload.count)])
                }
            }
            if resize { feed() }
            let begin = paired ? cpu() : DispatchTime.now().uptimeNanoseconds
            if resize {
                for width in [67, 123, 47, 101] { session.resize(cols: width, rows: 24) }
            } else {
                feed()
            }
            let elapsed = (paired ? cpu() : DispatchTime.now().uptimeNanoseconds) - begin
            let text = String(decoding: session.getBufferAsData(encoding: .utf8), as: UTF8.self)
            precondition(text.contains("end of output") && (measureScreen || text.count > 1024))
            if name == "footer" { precondition(text.contains("fixed footer")) }
            if paired {
                print(name, iteration, elapsed)
                fflush(stdout)
            } else if iteration > 0 {
                samples.append(Double(elapsed) / 1_000_000)
            }
        }
        if !paired { print(name, payload.count, "bytes", samples.sorted()[4], "ms") }
    }

    let code = "    let task = try await run(workspace: current, cwd: folder, options: [.debug])"
    let mixed = "│ ✓ src/commands/サンプル.swift │ +135 −92 │ compiling “café” ━━━━━━━━━━━━━━━━━━━━ 75%"
    if measureScroll {
        gridCost("stream", code)
        gridCost("footer", code)
        exit(0)
    }
    if measureResize {
        gridCost("resize", mixed + code, resize: true)
        exit(0)
    }
    if measureScreen {
        let csi = "\u{1b}["
        if measureErase {
            // Redraw a progress line, repaint a panel, then move a block
            // down and right across its source.
            gridCost("progress", "\(csi)6;1H\(csi)2K\(code)\(csi)6;19H\(csi)7Xbuilding")
            gridCost("panel", "\(csi)6;1H\(csi)0J\(mixed)")
            gridCost("rectangle", "\(csi)5;1H\(code)\(csi)4;1;18;80;1;5;2;1$v")
            exit(0)
        }
        // Repeated interactive redraws in the middle of a TUI. Keep
        // ordinary line feeds as a control for per-print overhead.
        gridCost("linefeed", code)
        gridCost("lines", "\(csi)4;22r\(csi)6;1H\(csi)6L\(code)\(csi)4M")
        gridCost("columns", "\(csi)?69h\(csi)4;90s\(csi)5;6H\(code)\(csi)6S\(csi)4T")
        gridCost("protected", "\(csi)2;1H\(csi)1\"qfixed\(csi)0\"q\(code)\(csi)?2K")
        exit(0)
    }
    gridCost("ascii", code)
    gridCost("color", "\u{1b}[32m✓\u{1b}[0m \u{1b}[1;33mtests\u{1b}[0m  \u{1b}[36m37 ms\u{1b}[0m")
    gridCost("mixed", mixed)
    gridCost("wide", String(repeating: "运行浏览器のテスト完了。", count: 4))
    gridCost("clusters", String(repeating: "🧑🏽‍💻 e\u{301} 🏳️‍🌈 क्‍ष ", count: 4))
    gridCost("resize", mixed + code, resize: true)
    exit(0)
}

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

// Compare whole commands and every possible cut, including separators
// and prefixes, against the original dependency.
let commands = [
    "1;2H", "5;16H", "?25l", "?25h", "2A", "7C", "0K", "3D", "4G", "2J",
    "0;1;3;4;31m", "0;38:2::90:60:240;48;5;127m", "0;38;2;12;34;56m",
    "999999999999999999C", ":1m", "4:3m", "2 q", "1;;4m", "1;2\u{08}m",
    "1;4:3;38:2::12:330:1;48;2;4;5;6;58:5:42m", "4:4;58;2;75;22;7;5;8m",
    "92;107;2;1;3;4;5;7;8;9;22;23;24;25;27;28;29m", "38:2:1:2:3;48:5:255m",
    "31;0;38m", "4:6;38:2:2;49;21m", "4:0;58;5;15;59m",
    "1B", "2E", "3F", "2I", "1Z", "1;4f", "1d", "4e", "8a", "5\u{60}",
    String(repeating: "0;", count: 23) + "1m",
    String(repeating: "0;", count: 24) + "1m"
]
let fixture = Terminal(delegate: sink, options: TerminalOptions(cols: 40, rows: 8, scrollback: 12))
// The malformed CSI fixture has parser-specific debug messages. Compare
// the actual cells, cursor and attributes with release logging settings.
fixture.silentLog = true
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

// Warm the style cache, then compare a single redraw with the same bytes
// fed one at a time. The last SGR changes style without writing a cell.
do {
    let esc = "\u{1b}["
    let warm = "\(esc)31m\(esc)32m\(esc)0m"
    let text = "\(esc)31mab\(esc)0m.\(esc)32mgo\(esc)0m\(esc)31m"
    for setup in ["", "\(esc)?7l", "\(esc)?69h\(esc)2;6s", "\(esc)4h", "\(esc)1\"q"] {
        func redraw(_ chunked: Bool) -> [String] {
            let term = Terminal(delegate: sink, options: TerminalOptions(cols: 12, rows: 4))
            term.feed(text: warm + "東京東京東京" + setup + "\(esc)1;2H\u{1b}]133;A\u{7}")
            if chunked {
                let bytes = Array(text.utf8)
                for i in bytes.indices { term.feed(buffer: bytes[i...i]) }
            } else {
                term.feed(text: text)
            }
            let style = term.currentAttribute.sgrSequence
            term.feed(text: "!\(esc)0m漢\(esc)32mX\(esc)0m?")
            let frame = term.makeRenderSnapshot(scope: .full)
            var result = ["\(style) \(frame.cursor.x) \(frame.cursor.y)"]
            for line in frame.lines {
                result.append("\(line.isWrapped) \(line.wrapsToNext)")
                for cell in line.cells {
                    result.append("\(cell.text) \(cell.attribute.sgrSequence) \(cell.widthState) \(cell.semanticContent) \(cell.isProtected)")
                }
            }
            return result
        }
        let full = redraw(false)
        precondition(full == redraw(true))
        print("colored row", full)
    }
}

// Real cursor setters clear pending wrap and can update dirty rows.
// Exercise both reverse wrapping modes, scrolling regions and tab stops.
do {
    let term = Terminal(delegate: sink, options: TerminalOptions(cols: 20, rows: 8))
    let esc = "\u{1b}["
    for command in [
        "2;6r", "?69h", "3;16s", "?6h", "1;1H", "70C", "99B", "9F", "12G",
        "?1045h", "1;1H", "4D", "9999D", "?1045l", "3g", "1;3H", "2I", "2Z",
        "?6l", "?69l", "r", "?45h", "1;1H", "0m" + String(repeating: "A", count: 22),
        "5D", "1;20H", "0mB\u{8}", "1D", "2E", "2F"
    ] {
        term.feed(text: esc + command)
        let cursor = term.getCursorLocation()
        print("position", cursor.x, cursor.y)
    }
}

// Feed OSC titles, resume messages, DCS requests and a nested observer
// one byte at a time, then in a single read. Observe actual replies.
do {
    let request = Array("\u{1b}P$qm\u{1b}\\".utf8)
    let resume = Array("\u{1b}]7577;resume\u{1b}\\".utf8)
    var stream = Array("\u{1b}]9001;outer ✓".utf8)
    stream.append(0x9c)
    stream += resume + request
    stream += Array("\u{1b}]7577;cancel\u{1b}[3;4HX".utf8)
    for width in [1, 2, 7, stream.count] {
        let messages = Sink()
        let term = Terminal(delegate: messages, options: TerminalOptions(cols: 40, rows: 8))
        var events: [String] = []
        term.registerOscHandler(code: 9001) { [weak term] payload in
            events.append(String(decoding: payload, as: UTF8.self))
            term?.feed(text: "\u{1b}]9002;nested\u{7}")
        }
        for code in [9002, 7577] {
            term.registerOscHandler(code: code) { events.append(String(decoding: $0, as: UTF8.self)) }
        }
        for offset in stride(from: 0, to: stream.count, by: width) {
            term.feed(buffer: stream[offset..<min(offset + width, stream.count)])
        }
        precondition(events == ["outer ✓", "nested", "resume"])
        precondition(!messages.replies.isEmpty)
        let cursor = term.getCursorLocation()
        precondition(cursor.x == 4 && cursor.y == 2)
        print("stream", width, Data(messages.replies).base64EncodedString())
    }
}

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

// Record semantic and styling state as well as text. A stale wide tail,
// protected blank or hyperlink can survive a visually correct first frame.
let glyphRuns = [
    "RGB \u{1b}[38;2;99;10;255m中A文BBB🧰 日本語 ✨\u{1b}[0m\r\nsimple",
    "👨🏿‍💻 ⚙️ 👨‍👩‍👧‍👦 🇨🇭🇯🇵 e\u{301} é क्‍ष عَرَبِيّ 한글 각",
    "\u{1b}]8;;https://grid.test/\u{7}│Docs ↗ 中文\u{1b}]8;;\u{7} plain",
    "\u{1b}]133;A\u{7}→ prompt\u{1b}]133;B\u{7} make ✓\u{1b}]133;C\u{7}result ✓",
    "ＡＢＣＤＥＦＧ\u{1b}[1;2Hxyz\u{1b}[1;7Hαβ\u{1b}[1;9H!",
    "\u{1b}[?7l界A界B界C界D界E界FGHIJKLMNø中文Z\u{1b}[?7h",
    "\u{1b}[?69h\u{1b}[2;8s\u{1b}[1;3H中Ａ βΑé你好 AB\u{1b}[?69l",
    "\u{1b}[4hÄ界B②C\u{1b}[4l\u{1b}[1\"q保護\u{1b}[0\"q",
    "\u{1b}(0qqqaxx\u{1b}(B╭─ paused ─╮",
    "\u{1b}[44m\u{1b}[2J\u{1b}[2;4HＡ✔ 🧰 x\u{1b}[0m"
]
var encoded = glyphRuns.map { Array($0.utf8) }
encoded.append([0xc0, 0x82, 0x41, 0xed, 0xa0, 0x80, 0xf4, 0x90, 0x80, 0x80, 0xe2, 0x41, 0x44, 0xc3])
var gridFrames = 0
for input in encoded {
    let bytes = [UInt8(0xd)] + input
    for cut in 1...bytes.count {
        let grid = Terminal(delegate: sink, options: TerminalOptions(cols: 17, rows: 4, scrollback: 24))
        if cut > 1 { grid.feed(buffer: bytes[1..<cut]) }
        if cut < bytes.count { grid.feed(buffer: bytes[cut...]) }
        let cursor = grid.getCursorLocation()
        print("grid", gridFrames, cursor.x, cursor.y, grid.getBufferAsData(encoding: .utf8).base64EncodedString())
        for y in 0..<4 {
            for x in 0..<17 {
                guard let cell = grid.getCharData(col: x, row: y) else { preconditionFailure("Missing cell") }
                let text = Data(cell.getText().utf8).base64EncodedString()
                print(x, y, text, cell.width, cell.attribute.sgrSequence, cell.isProtected,
                      cell.hasPayload, cell.getPayload() as? String ?? "", cell.semanticContent)
            }
        }
        gridFrames += 1
    }
}
print("grids", gridFrames)

let longGrid = Terminal(delegate: sink, options: TerminalOptions(cols: 80, rows: 8, scrollback: 1024))
let output = String(repeating: "λ│👩🏽‍💻 漢字한글 設定 ➝ compiling A\u{301} ", count: 26)
for i in 0..<512 {
    longGrid.feed(text: "\(i)\u{1b}[3\(i % 7)m\(output)\u{1b}[0m\r\n")
}
for cols in [37, 99, 2, 11, 180, 34, 79, 120] {
    longGrid.resize(cols: cols, rows: 8)
    let cursor = longGrid.getCursorLocation()
    print("reflow", cols, cursor.x, cursor.y, longGrid.getBufferAsData(encoding: .utf8).base64EncodedString())
}
print("resizes", 8)

// Compare the cursor, saved cursor, prompt marks and history while a pane
// changes height and width together, at the bottom and while reading back.
var viewports = 0
for history in [0, 9, 50000] {
    for readingBack in [false, true] {
        let pane = Terminal(delegate: sink, options: TerminalOptions(cols: 41, rows: 9, scrollback: history))
        for row in 0..<32 {
            let record = "\u{1b}]133;A\u{7}$ \u{1b}]133;B\u{7}check \(row)\u{1b}]133;C\u{7}"
            pane.feed(text: record + " " + String(repeating: "✓東京 ", count: row % 17) + "\r\n")
        }
        pane.feed(text: "saved\u{1b}7\r\nlive")
        if readingBack { pane.buffer.yDisp = max(0, pane.buffer.yDisp - 5) }
        for (cols, rows) in [(41, 5), (19, 13), (72, 8), (14, 4), (14, 9), (49, 19), (41, 9)] {
            pane.resize(cols: cols, rows: rows)
            let cursor = pane.getCursorLocation()
            let marks = (0..<rows).map { pane.semanticPromptMarks(at: $0).count }
            print("viewport", history, readingBack, cols, rows, cursor.x, cursor.y, pane.buffer.savedY,
                  pane.buffer.yDisp, marks, pane.getBufferAsData(encoding: .utf8).base64EncodedString())
            viewports += 1
        }
        pane.feed(text: "\u{1b}8!")
        print("resumed", pane.getBufferAsData(encoding: .utf8).base64EncodedString())
    }
}
print("viewports", viewports)

// A shell can redraw a styled prompt in place while the UI holds its
// previous frame. Exercise both halves of wide cells at partial margins,
// edits larger than the margin, and clusters on the last occupied column.
let editing = Terminal(delegate: sink, options: TerminalOptions(cols: 16, rows: 3, scrollback: 16))
var frames: [TerminalRenderSnapshot] = []
for op in ["@", "P"] {
    for column in [2, 3, 6, 9] {
        for amount in [1, 2, 17] {
            editing.feed(text: "\u{1b}[?69l\u{1b}[2J\u{1b}[H\u{1b}[1;38;2;1;2;3m漢字中文語界\u{1b}[0me\u{301}")
            editing.feed(text: "\u{1b}[?69h\u{1b}[2;9s\u{1b}[1;\(column)H\u{1b}[45m\u{1b}[\(amount)\(op)\u{1b}[0m")
            frames.append(editing.makeRenderSnapshot(scope: .full))
        }
    }
}
editing.feed(text: "\u{1b}[?69l\u{1b}[2J\u{1b}[H")
for i in 0..<513 {
    let scalar = Unicode.Scalar(0x4e00 + i)!
    editing.feed(text: "\u{1b}[38;2;10;\(i / 256);\(i % 256)m\(scalar)\u{301}\u{1b}[0m\r\n")
}
for cols in [9, 24, 7, 16] {
    editing.resize(cols: cols, rows: 4)
    frames.append(editing.makeRenderSnapshot(scope: .full))
}
for (i, frame) in frames.enumerated() {
    for line in frame.lines {
        print("edit", i, line.y, line.isWrapped, line.wrapsToNext)
        for cell in line.cells {
            print(cell.text.utf8.map(String.init).joined(separator: ","), cell.widthState,
                  cell.attribute.sgrSequence, cell.isProtected, cell.semanticContent)
        }
    }
}
print("edits", frames.count)

// Prime a small full scrollback ring at several offsets. Rotate regions
// across the physical end, then test clipping, protected text, shell marks
// and partial-width movement with and without the alternate screen.
let csi = "\u{1b}["
let rowCommands = ["2L", "3M", "2T", "3S", "65535L", "65535M", "65535T", "65535S"]
var screens = 0
for mode in 0..<4 {
    for (offset, command) in rowCommands.enumerated() {
        let session = Terminal(delegate: sink, options: TerminalOptions(cols: 18, rows: 7, scrollback: 5))
        for i in 0..<(14 + offset) { session.feed(text: "row\(i) 🧰\r\n") }
        if mode == 1 { session.feed(text: "\(csi)?1049h") }
        for y in 1...7 {
            let mark = mode == 3 ? "\u{1b}]133;A\u{7}" : ""
            session.feed(text: "\(csi)\(y);1H\(csi)3\(y)m\(mark)中\(y)界\(csi)1\"qfixed\(csi)0\"q-尾-🙂\(csi)0m")
        }
        if mode >= 2 { session.feed(text: "\(csi)?69h\(csi)2;13s") }
        session.feed(text: "\(csi)2;6r\(csi)3;4H\(csi)44m\(csi)\(command)\(csi)0m")
        func dumpScreen() {
            let frame = session.makeRenderSnapshot(scope: .full)
            print("screen", screens, frame.cursor.x, frame.cursor.y, frame.isAlternateScreen,
                  session.getBufferAsData(encoding: .utf8).base64EncodedString())
            for row in frame.lines {
                print(row.isWrapped, row.wrapsToNext)
                for cell in row.cells {
                    print(cell.widthState, cell.attribute.sgrSequence, cell.isProtected, cell.semanticContent)
                }
            }
            screens += 1
        }
        dumpScreen()
        session.feed(text: "\(csi)2;3H\u{1b}M\(csi)6;4H\u{1b}D\(csi)6;1H\n\(csi)4;4H\(csi)?2K\(csi)?0J")
        dumpScreen()
        if mode == 1 { session.feed(text: "\(csi)?1049l") }
        session.feed(text: "\(csi)?69l\(csi)r\(csi)7;1H\(csi)3S\r\nbottom")
        dumpScreen()
    }
}
print("screens", screens)

// Compare damage with a cleared baseline. Exercise both directions
// across a 64-row batch boundary, then write another character to
// expose any stale pending wrap.
var erasures = 0
for height in [5, 71] {
    for alternate in [false, true] {
        let session = Terminal(delegate: sink, options: TerminalOptions(cols: 18, rows: height, scrollback: 12))
        if alternate { session.feed(text: "\(csi)?1049h") }
        let commands = ["K", "1K", "2K", "9K", "?K", "?1K", "?2K", "X", "4X", "90X",
                        "J", "1J", "2J", "3J", "?J", "?1J", "?2J", "?3J",
                        "1;3;4;16$z", "1;3;4;16${", "87;1;3;4;16$x",
                        "1;1;4;16;1;2;2;1$v", "2;2;5;16;1;1;1;1$v", "2;2;5;16;1;2;3;1$v"]
        for (i, command) in commands.enumerated() {
            session.feed(text: "\(csi)?6l\(csi)r\(csi)H\(csi)0m")
            for y in 1...height {
                session.feed(text: "\(csi)\(y);1H\(y)界\(csi)1\"qABC\(csi)0\"q-尾🙂-hello!")
            }
            if i % 3 == 0 { session.feed(text: "\(csi)2;\(height - 1)r\(csi)?6h") }
            session.feed(text: "\(csi)2;\([1, 3, 18][i % 3])H\(csi)44m")
            if i % 3 == 2 { session.feed(text: "x") }
            session.clearUpdateRange()
            session.feed(text: csi + command)
            let delta = session.makeRenderSnapshot(scope: .dirty)
            print("erase", erasures, delta.dirtyRange?.startY ?? -1, delta.dirtyRange?.endY ?? -1,
                  delta.scrollDirtyRange?.startY ?? -1, delta.scrollDirtyRange?.endY ?? -1,
                  session.getTopVisibleRow(), session.buffer.totalLinesTrimmed)
            session.feed(text: "!")
            let full = session.makeRenderSnapshot(scope: .full)
            print(full.cursor.x, full.cursor.y, session.getBufferAsData(encoding: .utf8).base64EncodedString())
            for row in full.lines {
                print(row.isWrapped, row.wrapsToNext, row.cells.map {
                    "\($0.widthState)\($0.attribute.sgrSequence)\($0.isProtected ? 1 : 0)"
                }.joined(separator: "|"))
            }
            erasures += 1
        }
    }
}
print("erasures", erasures)

// When output scrolls above a footer, full rings evict a row before
// inserting the new one. Compare the retained text and both damage ranges
// at every physical offset, including growing and alternate screens.
var scrolls = 0
for history in [0, 1, 7, 31] {
    for bottom in [2, 4, 7] {
        for alternate in [false, true] {
            let session = Terminal(delegate: sink, options: TerminalOptions(cols: 20, rows: 7, scrollback: history))
            if alternate { session.feed(text: "\(csi)?1049h") }
            for i in 1...7 { session.feed(text: "\(csi)\(i);1Hfixed-\(i) 🧰") }
            session.feed(text: "\(csi)1;\(bottom)r\(csi)\(bottom);1H")
            for i in 0..<48 {
                session.clearUpdateRange()
                let text = i % 4 == 0 ? "wide 中 " + String(repeating: "x", count: 18) : "code"
                session.feed(text: "\r\(text) \(i)\r\n")
                let frame = session.makeRenderSnapshot(scope: .dirty)
                let buffer = session.getBufferAsData(encoding: .utf8)
                print("scroll", scrolls, session.buffer.totalLinesTrimmed, session.getTopVisibleRow(),
                      frame.dirtyRange?.startY ?? -1, frame.dirtyRange?.endY ?? -1,
                      frame.scrollDirtyRange?.startY ?? -1, frame.scrollDirtyRange?.endY ?? -1,
                      buffer.base64EncodedString())
                if bottom < 7 {
                    precondition(session.getText(col: 0, row: 6) == "f")
                }
                scrolls += 1
            }
        }
    }
}
print("scrolls", scrolls)

// More than one batch of physical slots. Collect while the normal ring
// is parked, then resolve every surviving link by its absolute row.
let links = Terminal(delegate: sink, options: TerminalOptions(cols: 12, rows: 6, scrollback: 160))
for i in 0..<210 {
    links.feed(text: "\u{1b}]8;;https://links.test/\(i)\u{7}x\u{1b}]8;;\u{7}\r\n")
}
links.feed(text: "\(csi)?1049h\(csi)H\u{1b}]8;;https://alt.test/\u{7}y\u{1b}]8;;\u{7}")
links.garbageCollectPayload()
precondition(links.getCharData(col: 0, row: 0)?.getPayload() as? String == ";https://alt.test/")
links.feed(text: "\(csi)?1049l")
links.garbageCollectPayload()
var surviving = 0
for i in 0..<210 {
    guard let line = links.getScrollInvariantLine(row: i) else { continue }
    precondition(line[0].getPayload() as? String == ";https://links.test/\(i)")
    surviving += 1
}
precondition(surviving > 128)
print("links", surviving)

// Exercise batches that end exactly at capacity and immediately before
// a mode change. Replaying every byte separately splits every CR/LF pair.
let plain = String(repeating: "one line\r\n", count: 32)
let colored = String(repeating: "\(csi)31mjob\(csi)0m 東京 ✓\r\n", count: 35)
let warm = "\(csi)31mred\(csi)0m\(csi)5;1H"
let mixedRows = [
    warm + colored + "\(csi)31mfinished\r\nready\r\nend",
    warm + "東京\r\n✓\r\n\r\n\(csi)31mnext\r\n\(csi)44mbackground\(csi)0m",
    warm + colored + "\(csi)31m1234567890123456界\r\ne\u{301}\r\n👨‍👩‍👧‍👦",
    warm + "\(csi)31mone\r\ntwo\r\n\(csi)0mthree\r\n\(csi)38:2::20:40:60mcolor\r\n\(csi)0m",
    warm + "\(csi)?1049h\(csi)2;2H\(csi)2K\(csi)31m東京\(csi)0m ✓\(csi)2;3H\(csi)31mok\(csi)0m!",
    warm + "\(csi)1;1H\(csi)2K\(csi)31m東京\(csi)0m1234567890123X\(csi)3;1H\(csi)4X✓",
    warm + "\(csi)31ma\r\nb\r\n\u{1b}]8;;https://example.test/\u{7}✓\r\n界\r\n\u{1b}]8;;\u{7}end",
    warm + "\(csi)2;4r\(csi)4;1H\(csi)31mab\r\n東京\r\n✓\r\n\(csi)0m",
    "\(csi)32mok\(csi)0m✓\(csi)32m東京\(csi)0m café\r\n\(csi)32mok\(csi)0m✓\(csi)32m東京\(csi)0m café",
    "\(csi)31mwide\(csi)0m界\(csi)31me\u{301}\(csi)0m👩‍💻\r\n\(csi)31mwide\(csi)0m界\(csi)31me\u{301}\(csi)0m👩‍💻",
    "\(csi)3;2H\(csi)2Kstatus\(csi)3Dgo\(csi)2G\(csi)4Xnext\(csi)K!\r\n",
    "\(csi)32m\(plain)\(plain)\(csi)0m\(csi)5;1H\(csi)2K12345678901234567X",
    "\(csi)2;1H漢字\(csi)2;2H\(csi)1Kwide\(csi)2;3He\u{301}\r\n",
    "\(csi)2;5r\(csi)?6h\(csi)2;2H\(csi)2Korigin\(csi)?6l\(csi)Hdone",
    "\(csi)5;1H\(plain)\r\n\r\n\(plain)\(csi)5;1H\(csi)2Kok\r\n",
    plain + plain + "\n\r\nlast line",
    "\(csi)?1049h\(plain)\(csi)?1049l\(plain)\rinside",
    "\(csi)?69h\(csi)4;12s\(csi)2;5r\(csi)5;15H\r\n123\n\n\(csi)5;1H\r\nL",
    "\(csi)?69h\(csi)4;12s\(csi)?6h\(csi)20hwide界\nline\r\n\(csi)20l42",
    "\(csi)?7l\(csi)1\"q12345678901234567\r\nfixed\rA\n\(csi)0\"qunprotected",
    "\u{1b}(0qq\r\naxx\n\u{1b}(B\(csi)4h中\r\nmixed ✓ 👨‍👩‍👧‍👦\n\(csi)4lA",
    "\u{1b}]133;A\u{7}→ \u{1b}]133;B\u{7}cargo check\r\n\u{1b}]133;C\u{7}\(plain)finished\r\n",
    "\u{1b}]8;;https://example.test/\u{7}links\r\n中文\n\n\u{1b}]8;;\u{7}plain\r\n",
]
var outputCases = 0
for bytes in mixedRows.map({ [UInt8(0)] + $0.utf8 }) {
    for width in [1, 2, 7, 31, 64, bytes.count] {
        let test = Terminal(delegate: sink, options: TerminalOptions(cols: 17, rows: 5, scrollback: 8))
        for start in stride(from: 1, to: bytes.count, by: width) {
            test.feed(buffer: bytes[start..<min(start + width, bytes.count)])
        }
        let frame = test.makeRenderSnapshot(scope: .full)
        print("output", outputCases, frame.cursor.x, frame.cursor.y, frame.isAlternateScreen,
              test.buffer.totalLinesTrimmed, test.currentAttribute.sgrSequence,
              test.getBufferAsData(encoding: .utf8).base64EncodedString())
        for row in frame.lines {
            print(row.isWrapped, row.wrapsToNext)
            for cell in row.cells {
                print(cell.widthState, cell.attribute.sgrSequence, cell.isProtected, cell.semanticContent)
            }
        }
        outputCases += 1
    }
}
print("batches", outputCases)
