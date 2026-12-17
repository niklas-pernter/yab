#if PHANTOM_RUST
import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor
struct PhantomSessionShapeTests {
    private func tab(_ path: String, shy: Bool = false, bench: Bool = false) -> Tab {
        _ = NSApplication.shared
        let tab = Tab(shy: shy, bench: bench, later: .nonPersistent(), factory: .webKitOnly)
        tab.restore(url: URL(string: "https://shape.test/" + path)!, title: path)
        return tab
    }

    @Test func switchingAndNormalNavigationReuseTheSavedRow() {
        let tracker = PhantomSessionShape()
        let row = [tab("a"), tab("b")]
        tracker.record(row)
        for index in 0..<100 {
            let active = row[index % 2]
            active.touch()
            active.visits += 1
            #expect(!tracker.differs(row))
        }
        row[0].restore(url: URL(string: "https://other.test/")!, title: "Moved")
        #expect(!tracker.differs(row))
        tracker.record(row)
        #expect(tracker.scans == 1)
        tracker.invalidate()
        #expect(tracker.differs(Array(row.reversed())))
        tracker.invalidate()
        #expect(!tracker.differs(row))
    }

    @Test func anEligibleTabAppearingAndAPinRenameCanRushAWrite() {
        let tracker = PhantomSessionShape()
        let page = tab("a")
        let row = [page]
        tracker.record(row)
        page.restore(url: URL(string: "about:blank")!, title: "")
        #expect(tracker.differs(row))
        tracker.record(row)
        page.restore(url: MailPage.url, title: "Mail")
        #expect(!tracker.differs(row))
        page.pin = "Inbox"
        #expect(tracker.differs(row))
        tracker.record(row)
        page.pin = "Café"
        #expect(tracker.differs(row))
        tracker.record(row)
        page.pin = "Cafe\u{301}"
        #expect(!tracker.differs(row))
        page.pin = nil
        #expect(tracker.differs(row))
    }

    @Test func terminalPagesCountForTheLocalCheckpoint() {
        let tracker = PhantomSessionShape()
        let page = tab("a")
        page.restore(url: URL(string: "about:blank")!, title: "")
        tracker.record([page])
        page.restore(url: TerminalPage.url, title: "Shell")
        #expect(tracker.differs([page]))
        tracker.record([page])
        page.restore(url: URL(string: "about:blank")!, title: "")
        #expect(tracker.differs([page]))
    }

    @Test func privateAndAgentRowsRemainExcludedUntilAdoption() {
        let tracker = PhantomSessionShape()
        let borrowed = tab("agent", bench: true)
        let row = [tab("private", shy: true), borrowed]
        #expect(!tracker.differs(row))
        borrowed.adopt()
        #expect(tracker.differs(row))
        tracker.record(row)
        let other = PhantomSessionShape()
        other.record(row)
        borrowed.kept = true
        #expect(tracker.differs(row))
        #expect(other.differs(row))
        borrowed.kept = false
        #expect(!tracker.differs(row))
    }
}
#endif
