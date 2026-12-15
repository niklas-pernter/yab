// Link this fixture against each build's SwiftTerm.o and compare stdout.
// Feed byte slices with nonzero starting indices, splitting UTF-8, CSI and
// OSC sequences. Exercise line reuse, alternate screens, trim and reflow.
import Foundation
import SwiftTerm

final class Sink: TerminalDelegate {
    func send(source: Terminal, data: ArraySlice<UInt8>) {}
}

let sink = Sink()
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
