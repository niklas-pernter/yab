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
