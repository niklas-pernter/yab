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
        String(repeating: "x", count: 63) + "\u{1b}[32me\u{301}\u{1b}[0m text e\u{301}!",
        "",
    ]

    // Check glyph positions on both sides of each 64-unit boundary,
    // including a cluster that occupies more than one complete block.
    static func checkCellOrdinals() {
        let attributes = SnapshotTextAttributes([:])
        for prefix in [0, 1, 62, 63, 64, 65, 128] {
            var builder = TerminalView.ViewLineSegmentBuilder(column: 2, columnWidth: 1)
            var expected = Array(0..<prefix)
            if prefix > 0 {
                builder.append(text: String(repeating: "x", count: prefix), attributes: attributes,
                               cellUTF16Lengths: Array(repeating: 1, count: prefix))
                precondition(builder.buildIfNeeded()!.utf16ToCellOrdinal == expected)
            }
            let tail = ["e\u{301}", "👩🏽‍💻", "a", "b" + String(repeating: "\u{301}", count: 140), "c"]
            for (i, text) in tail.enumerated() {
                builder.append(text: text, attributes: attributes, cellUTF16Lengths: [text.utf16.count])
                expected.append(contentsOf: repeatElement(prefix + i, count: text.utf16.count))
            }
            let segment = builder.buildIfNeeded()!
            precondition(segment.utf16ToCellOrdinal == expected)
            for (i, cell) in expected.enumerated() {
                precondition(segment.cellOrdinal(forUTF16: i) == cell)
            }
            precondition(segment.cellOrdinal(forUTF16: -1) == expected.last!)
            precondition(segment.cellOrdinal(forUTF16: expected.count) == expected.last!)
            let range = CFRange(location: prefix + 1, length: 2)
            precondition(segment.cellOrdinals(in: range) == (prefix..<(prefix + 2)))
        }
    }

    static func rgb(_ color: NSColor) -> String {
        guard let value = color.usingColorSpace(.sRGB) else { return color.colorSpace.description }
        return [value.redComponent, value.greenComponent, value.blueComponent,
                value.alphaComponent].map { String(Int(($0 * 65535).rounded())) }.joined(separator: ",")
    }

    static func checkScrolledRows() {
        let view = TerminalView(frame: .zero, font: nil, options: TerminalOptions(cols: 40, rows: 7, scrollback: 9))
        view.frameDriver.invalidate()
        let live = TerminalSnapshot()
        func compare() {
            let fresh = TerminalSnapshot()
            let previous = live.rows.map { ($0.sourceIdentity, $0.sourceGeneration, $0.revision) }
            view.withTerminal { terminal in
                let state = FrameViewState(view: view)
                let selection = SnapshotSelectionState(selection: view.selection)
                for frame in [live, fresh] {
                    _ = frame.refresh(terminal: terminal, viewState: state, selection: selection, search: view.search)
                }
            }
            precondition(live.rows.count == fresh.rows.count)
            precondition(live.searchMatchRows == fresh.searchMatchRows)
            for i in live.rows.indices {
                let row = live.rows[i]
                let expected = fresh.rows[i]
                precondition(row.sourceIdentity == expected.sourceIdentity && row.sourceGeneration == expected.sourceGeneration)
                precondition(row.resolvedText == expected.resolvedText && row.resolvedCharacters == expected.resolvedCharacters)
                precondition(row.line.translateToString(trimRight: false) == expected.line.translateToString(trimRight: false))
                precondition(row.bidiLayout?.logicalToVisualCol == expected.bidiLayout?.logicalToVisualCol)
                if i < previous.count, previous[i].0 != row.sourceIdentity || previous[i].1 != row.sourceGeneration {
                    precondition(row.revision != previous[i].2)
                }
            }
        }
        for i in 0..<30 {
            view.feed(text: "task \(i) e\u{301} 👩🏽‍💻 日本 שלום\r\n")
            if i == 19 { view.feed(text: "\u{1b}7\u{1b}[2;5H!\u{1b}8") }
            if i == 27 {
                // The next two trims move the match while yDisp stays fixed.
                view.highlightsAllSearchMatches = true
                precondition(view.findNext("task 26", scrollToResult: false))
            }
            compare()
        }
        // Task 26 starts on screen row 2, leaves the viewport, then returns.
        precondition(live.searchMatchRows[2] == [0..<7])
        for distance in [1, 5, 3, 0] {
            let oldTop = live.firstRow
            let previous = live.rows.map { ($0.line, $0.line.generation) }
            view.withTerminal { terminal in
                terminal.buffer.yDisp = max(0, terminal.buffer.yBase - distance)
            }
            compare()
            let matches = live.rows.indices.map { $0 == 2 + distance ? [0..<7] : [] }
            precondition(live.searchMatchRows == matches)
            if CommandLine.arguments.contains("--after") {
                // copyForSnapshot bumps generation even when the text is identical.
                let shift = live.firstRow - oldTop
                precondition(shift != 0 && abs(shift) < previous.count)
                for i in live.rows.indices where previous.indices.contains(i + shift) {
                    let (line, generation) = previous[i + shift]
                    precondition(live.rows[i].line === line && line.generation == generation)
                }
            }
        }
        view.feed(text: "\u{1b}[?1049halternate")
        compare()
        view.feed(text: "\u{1b}[?1049l")
        compare()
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
        checkCellOrdinals()
        checkScrolledRows()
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
