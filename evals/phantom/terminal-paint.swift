// Only linked into the paired SwiftTerm fixture. No shell or user profile.
import AppKit
@testable import SwiftTerm

@main @MainActor
struct PaintReplay {
    static let lines = [
        "    let session = index.activate(tab, previous: last) // let the active job keep running",
        "\u{1b}[1;34mlet\u{1b}[0m color = \u{1b}[38;2;40;120;204mblue\u{1b}[0m + \u{1b}[4;32mgreen\u{1b}[0m and \u{1b}[9;3mobsolete\u{1b}[0m",
        "build │ e\u{301} 日本 🇨🇭 👩🏾‍💻 👨‍👩‍👦  │ complete  ▇▇▇  finished",
        "public \u{1b}[8mhidden\u{1b}[0m visible",
        "view \u{1b}]8;;https://example.test\u{7}the link\u{1b}]8;;\u{7} https://example.test",
        "\u{1b}[48;5;27m  solid background  \u{1b}[0m\u{1b}[48;2;40;90;160m\u{1b}[K\u{1b}[0m",
        "① עברית ② العربية ③",
        String(repeating: "é", count: 100),
        "",
    ]

    static func rgb(_ color: NSColor) -> String {
        guard let value = color.usingColorSpace(.sRGB) else { return color.colorSpace.description }
        return [value.redComponent, value.greenComponent, value.blueComponent,
                value.alphaComponent].map { String(Int(($0 * 65535).rounded())) }.joined(separator: ",")
    }

    static func color(_ value: PlainColor) -> String {
        switch value {
        case .rgb(let packed): return String(packed)
        case .color(let native): return rgb(native)
        }
    }

    static func record(_ snapshot: TerminalSnapshot, _ context: SnapshotRenderContext) {
        let builder = SnapshotTextBuilder()
        for (i, row) in snapshot.rows.enumerated() {
            let index = snapshot.firstRow + i
            let info = builder.buildAttributedString(row: row, absoluteRow: index, context: context)
            print("row", index, info.boxDrawings.count, info.blockElements.count, info.powerlineGlyphs.count)
            for segment in info.segments {
                let text = segment.attributedString
                print(segment.column, segment.columnWidth, segment.characterCount, segment.utf16ToCellOrdinal,
                      Data(text.string.utf8).base64EncodedString())
                if i == 3 { precondition(!text.string.contains("hidden")) }
                text.enumerateAttributes(in: NSRange(location: 0, length: text.length)) { attrs, range, _ in
                    let values = attrs.map { key, value -> String in
                        if let c = value as? NSColor { return key.rawValue + rgb(c) }
                        if let f = value as? NSFont { return key.rawValue + f.fontName }
                        if let n = value as? NSNumber { return key.rawValue + n.stringValue }
                        return key.rawValue
                    }
                    print(range.location, range.length, values.sorted())
                }
            }
            if let plain = builder.plainRow(row: row, absoluteRow: index, context: context) {
                print("plain", Data(plain.codes).base64EncodedString())
                for run in plain.runs {
                    let style = run.style
                    print(run.start, run.end, style.fontIndex, color(style.foreground), color(style.background),
                          style.explicitBackground, style.selectionBackground.map(rgb) ?? "",
                          style.underline?.nsStyle ?? 0, style.strikethrough != nil)
                }
            } else {
                precondition(i != 0)
            }
            for skip in [true, false] {
                for trim in [true, false] {
                    for (start, end) in [(0, -1), (1, 16), (12, 63), (3, 3)] {
                        let text = row.line.translateToString(trimRight: trim, startCol: start, endCol: end,
                                                              skipNullCellsFollowingWide: skip)
                        print("text", i, start, end, trim, skip, Data(text.utf8).base64EncodedString())
                    }
                }
            }
        }
    }

    static func cpuTime() -> Int {
        var time = timespec()
        precondition(clock_gettime(CLOCK_THREAD_CPUTIME_ID, &time) == 0)
        return time.tv_sec * 1_000_000_000 + time.tv_nsec
    }

    static func measure(_ snapshot: TerminalSnapshot, _ context: SnapshotRenderContext) {
        let builder = SnapshotTextBuilder()
        for (name, i) in [("code", 0), ("styled", 1), ("mixed", 2), ("plain", 1), ("export", 0)] {
            let row = snapshot.rows[i]
            let index = snapshot.firstRow + i
            for iteration in 0..<26 {
                precondition(readLine() != nil)
                let elapsed = autoreleasepool {
                    var sum = 0
                    let start = cpuTime()
                    for _ in 0..<500 {
                        switch name {
                        case "plain":
                            let plain = builder.plainRow(row: row, absoluteRow: index, context: context)!
                            sum += plain.runs.count + plain.codes.count
                        case "export":
                            sum += row.line.translateToString(trimRight: true, skipNullCellsFollowingWide: true).utf8.count
                        default:
                            let line = builder.buildAttributedString(row: row, absoluteRow: index, context: context)
                            sum += line.segments[0].attributedString.length
                        }
                    }
                    precondition(sum > 0)
                    return cpuTime() - start
                }
                print(name, iteration, elapsed)
                fflush(stdout)
            }
        }
    }

    static func main() {
        _ = NSApplication.shared
        let view = TerminalView(frame: .zero, font: nil, options: TerminalOptions(cols: 120, rows: lines.count))
        view.frameDriver.invalidate()
        view.feed(text: lines.joined(separator: "\r\n"))
        for pass in 0..<3 {
            view.linkHighlightMode = pass == 0 ? .always : .hover
            if pass == 1 {
                view.linkHighlightRange = [.init(row: 4, range: 8..<12), .init(row: 4, range: 14..<34)]
                view.highlightsAllSearchMatches = true
                view.searchMatchBackgroundColor = .yellow
                precondition(view.findNext("let", scrollToResult: false))
            } else if pass == 2 {
                view.withTerminal { _ in
                    view.selection.setSelection(start: Position(col: 6, row: 0), end: Position(col: 24, row: 1))
                }
            }
            let snapshot = TerminalSnapshot()
            view.withTerminal { terminal in
                _ = snapshot.refresh(terminal: terminal, viewState: FrameViewState(view: view),
                                     selection: SnapshotSelectionState(selection: view.selection),
                                     search: view.search)
            }
            precondition(snapshot.rows.count == lines.count)
            let context = SnapshotRenderContext(viewState: FrameViewState(view: view), snapshot: snapshot)
            if CommandLine.arguments.contains("--paired") {
                measure(snapshot, context)
                return
            }
            if pass == 1 {
                precondition(context.searchMatchColumns(forRow: 0).contains(57..<60))
            }
            if pass == 2 {
                let selection = view.getSelection() ?? ""
                precondition(selection.contains("session") && selection.contains("color"))
                print("selection", Data(selection.utf8).base64EncodedString())
                let mixed = view.withTerminal { terminal in
                    terminal.getText(start: Position(col: 0, row: 2), end: Position(col: 120, row: 7))
                }
                precondition(mixed.contains("日本") && mixed.contains("https://example.test"))
                print("copy", Data(mixed.utf8).base64EncodedString())
            }
            record(snapshot, context)
        }
    }
}
