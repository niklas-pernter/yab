#if PHANTOM_RUST
import AppKit
import Testing
@testable import SwiftTerm

@MainActor
struct PhantomTerminalFrameTests {
    private func makeView() -> TerminalView {
        TerminalView(frame: .zero, font: nil,
                     options: TerminalOptions(cols: 16, rows: 4, scrollback: 24))
    }

    private func refresh(_ frame: TerminalSnapshot, from view: TerminalView) {
        view.withTerminal { terminal in
            _ = frame.refresh(terminal: terminal, viewState: FrameViewState(view: view),
                              selection: SnapshotSelectionState(selection: view.selection))
        }
    }

    @Test func mixedRedrawsAndFullScrollbackMatchIndividualWrites() {
        let batch = makeView(), single = makeView()
        defer { batch.updateUiClosed(); single.updateUiClosed() }
        let esc = "\u{1b}["
        var parts = (0..<91).map { "row \($0)\r\n" }
        parts += ["\r\n", "0123456789abcdef\r\n", "漢字\r\n", "tail\r\n", "last\r\n"]
        parts += [esc + "2;3H", esc + "2K", "hello", esc + "2D", "two", esc + "4G",
                  esc + "4X", "🧪", esc + "3;1H", "0123456789abcdef", "wrap",
                  esc + "2K", "after", esc + "1;1H", esc + "2"]
        batch.feed(text: parts.joined())
        for part in parts { single.feed(text: part) }
        batch.feed(text: "Kdone")
        single.feed(text: "Kdone")
        #expect(batch.getBufferAsData() == single.getBufferAsData())
        let a = TerminalSnapshot(), b = TerminalSnapshot()
        refresh(a, from: batch)
        refresh(b, from: single)
        #expect(a.totalLinesTrimmed > 0 && a.totalLinesTrimmed == b.totalLinesTrimmed)
        #expect(a.x == b.x && a.y == b.y && a.yBase == b.yBase && a.yDisp == b.yDisp)
        #expect(a.rows.map(\.resolvedText) == b.rows.map(\.resolvedText))
    }

    @Test func identicalRedrawKeepsTheFrameButAnAttributeChangeInvalidatesIt() {
        let view = makeView()
        defer { view.updateUiClosed() }
        let frame = TerminalSnapshot()
        let text = "\u{1b}[1;1H\u{1b}[2Kworking"
        view.feed(text: text)
        refresh(frame, from: view)
        let revision = frame.rows[0].revision
        let generation = frame.rows[0].sourceGeneration
        view.feed(text: text)
        refresh(frame, from: view)
        #expect(frame.rows[0].sourceGeneration != generation)
        #expect(frame.rows[0].revision == revision)
        view.feed(text: "\u{1b}[5m" + text)
        refresh(frame, from: view)
        #expect(frame.rows[0].revision != revision && frame.rows[0].hasBlink)
    }

    @Test func statusLeaderIsPublishedWithItsOwnRecords() {
        let view = makeView()
        defer { view.updateUiClosed() }
        func report(_ fields: String) { view.feed(text: "\u{1b}]7501;" + fields + "\u{7}") }
        report("state=working:id=one")
        report("state=blocked:id=two")
        let old = view.programStatusRecords
        #expect(view.leadingProgramStatus(in: old)?.id == "two")
        report("state=blocked:id=one")
        #expect(view.leadingProgramStatus(in: view.programStatusRecords)?.id == "two")
        report("state=working:id=two")
        #expect(view.leadingProgramStatus(in: old) == nil)
        #expect(view.leadingProgramStatus(in: view.programStatusRecords)?.id == "one")
        report("state=clear:id=one")
        #expect(view.leadingProgramStatus(in: view.programStatusRecords)?.id == "two")
    }

    @Test func aNewContinuationInvalidatesTheEarlierRow() {
        let view = makeView()
        defer { view.updateUiClosed() }
        let frame = TerminalSnapshot()
        view.feed(text: "0123456789abcdef")
        refresh(frame, from: view)
        let old = frame.rows[0].revision
        view.feed(text: "א")
        refresh(frame, from: view)
        #expect(frame.rows[1].line.isWrapped)
        #expect(frame.rows[0].revision != old)
    }

    @Test func scrollAndOverwriteMoveBlinkAndGraphemeMetadataWithTheirRows() {
        let view = makeView()
        defer { view.updateUiClosed() }
        let frame = TerminalSnapshot()
        view.feed(text: "plain\r\n\u{1b}[5mX👩‍💻\u{1b}[0m\r\nthird\r\nfourth")
        refresh(frame, from: view)
        #expect(frame.rows.map(\.hasBlink) == [false, true, false, false])
        #expect(frame.rows[1].resolvedText[1] == "👩‍💻")
        let old = frame.rows[1].sourceIdentity
        view.feed(text: "\r\nfifth")
        refresh(frame, from: view)
        #expect(frame.rows.first?.sourceIdentity == old)
        #expect(frame.rows.map(\.hasBlink) == [true, false, false, false])
        #expect(frame.rows[0].resolvedText[1] == "👩‍💻")
        view.feed(text: "\u{1b}[H\u{1b}[2Kreplacement")
        refresh(frame, from: view)
        #expect(frame.rows.map(\.hasBlink) == [false, false, false, false])
        #expect(frame.rows[0].resolvedText.isEmpty)
    }

    @Test func reusedBuffersLeaveEarlierRowsAndConcealedTextIntact() throws {
        let view = makeView()
        defer { view.updateUiClosed() }
        let frame = TerminalSnapshot()
        view.feed(text: "visible\r\n\u{1b}[8mhidden\u{1b}[0m!\r\nwide 漢字")
        refresh(frame, from: view)
        let context = SnapshotRenderContext(viewState: FrameViewState(view: view), snapshot: frame)
        let builder = SnapshotTextBuilder()
        func plain(_ i: Int) -> [UInt8]? {
            builder.plainRow(row: frame.rows[i], absoluteRow: frame.firstRow + i, context: context)?.codes
        }
        let first = try #require(plain(0))
        let second = try #require(plain(1))
        #expect(plain(2) == nil)
        let shaped = builder.buildAttributedString(row: frame.rows[2], absoluteRow: frame.firstRow + 2,
                                                    context: context)
        #expect(shaped.segments.map { $0.attributedString.string }.joined().contains("漢字"))
        #expect(String(decoding: first.prefix(7), as: UTF8.self) == "visible")
        #expect(String(decoding: second.prefix(7), as: UTF8.self) == "      !")
    }

    @Test func cursorCommandsMatchIndividualFeedsIncludingSplitEscapes() {
        let combined = makeView(), separate = makeView()
        defer { combined.updateUiClosed(); separate.updateUiClosed() }
        let chunks = ["sixteen columns!", "\u{1b}[2;3H", "\u{1b}[2B", "\u{1b}[4C", "\u{1b}[2D",
                      "\u{1b}[31m", "R", "\u{1b}[0m", "\u{1b}[2A", "\u{1b}[4G", "\u{1b}[1F",
                      "\u{1b}[2;2H", "\u{1b}[2K", "K", "\u{1b}[4;1H", "\u{1b}[3C", "\u{1b}[2"]
        combined.feed(text: chunks.joined())
        for chunk in chunks { separate.feed(text: chunk) }
        combined.feed(text: "DX")
        separate.feed(text: "DX")
        #expect(combined.getBufferAsData() == separate.getBufferAsData())
        let a = TerminalSnapshot(), b = TerminalSnapshot()
        refresh(a, from: combined)
        refresh(b, from: separate)
        #expect(a.cursor?.logicalCol == b.cursor?.logicalCol)
    }

    @Test func statusLookupFollowsReplacementsAndSubtreeRemoval() {
        let view = makeView()
        defer { view.updateUiClosed() }
        func report(_ fields: String) { view.feed(text: "\u{1b}]7501;" + fields + "\u{7}") }
        report("state=working:app=codex")
        report("state=working:id=run/task:progress=15")
        report("state=working:id=run/task:progress=40")
        report("state=blocked:id=other")
        report("state=working:id=run:app=claude")
        let child = view.withTerminal { $0.programStatus(id: "run/task") }
        #expect(child?.progress == 40)
        #expect(child?.effectiveApp == "claude")
        report("state=clear:id=run")
        let cleared = view.withTerminal { $0.programStatus(id: "run/task") }
        let kept = view.withTerminal { $0.programStatus(id: "other") }
        #expect(cleared == nil)
        #expect(kept?.state == .blocked && kept?.effectiveApp == "codex")
    }
}
#endif
