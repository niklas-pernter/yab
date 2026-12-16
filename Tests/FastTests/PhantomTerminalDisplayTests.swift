#if PHANTOM_RUST
import Testing
@testable import Fast

@MainActor
struct PhantomTerminalDisplayTests {
    @Test func spinnerAndDirectionMarksMatchNativeCleanup() {
        let titles = ["", "   ", "★", "★ Folder", "\u{202E}✳ Folder", "Work\u{200d}ing",
                      "🌀  編集 📁", "\u{1b} [1m", "a★ Folder", "e\u{301}", "é"]
        for title in titles {
            for old in [nil, "", "Folder", "編集 📁", "é", "Working"] as [String?] {
                let result = PhantomTerminalDisplay.cleaned(title, matching: old)
                #expect(result == TerminalSession.plainInSwift(title))
            }
        }
        #expect(PhantomTerminalDisplay.cleaned(nil, matching: "old") == nil)
    }

    @Test func shellChildAndStatusTitlePrecedence() {
        var display = PhantomTerminalDisplay()
        func update(_ group: Int32, assigning: Bool = false, report: String? = nil) -> PhantomTerminalDisplay.Source {
            display.update(group: group, command: group == 0 ? nil : "codex", agent: group != 0,
                           said: "Project", assigning: assigning, report: report,
                           status: .absent, inFront: false).title
        }
        #expect(update(0, assigning: true) == .folder)
        #expect(update(10) == .agent)
        #expect(update(10, assigning: true) == .window)
        #expect(update(10, report: "Task") == .report)
        #expect(update(10, report: "") == .agent)
        #expect(update(10) == .window)
        #expect(update(11) == .agent)
        #expect(update(0) == .folder)
    }

    @Test func onlyOutstandingResultsNeedTheLiveWindow() {
        var display = PhantomTerminalDisplay()
        var checks = 0
        func front(_ visible: Bool) -> Bool { checks += 1; return visible }
        func event(_ state: PhantomTerminals.State, visible: Bool = false) -> PhantomTerminalDisplay.Presentation {
            display.update(group: 10, command: "build", agent: false, said: nil, assigning: false,
                           report: nil, status: state, inFront: front(visible))
        }
        let initial = event(.absent)
        #expect(initial.running && initial.title == .command)
        let working = event(.working)
        #expect(working.pose == .think && !working.running)
        #expect(event(.blocked).pose == .hand)
        #expect(checks == 0)
        let done = event(.done)
        #expect(done.pose == .done && done.unseen)
        #expect(checks == 1)
        let visited = event(.done, visible: true)
        #expect(visited.pose == nil && !visited.unseen)
        #expect(event(.done) == visited)
        #expect(checks == 2)
        #expect(event(.failed).pose == .stuck)
        #expect(checks == 3)
    }

    @Test func repeatedEventsStillNoticeOwnershipAndVisits() {
        var display = PhantomTerminalDisplay()
        func event(_ state: PhantomTerminals.State, visible: Bool) {
            _ = display.update(group: 10, command: "codex", agent: true, said: "Project",
                               assigning: true, report: nil, status: state, inFront: visible)
        }
        event(.working, visible: false)
        #expect(!display.needsRefresh(group: 10, command: false, titleChanged: false, assigning: true))
        #expect(!display.needsRefresh(group: 10, command: false, titleChanged: false, status: .working))
        #expect(display.needsRefresh(group: 20, command: false, titleChanged: false, assigning: true))
        #expect(display.needsRefresh(group: 10, command: false, titleChanged: false, status: .done))
        event(.done, visible: false)
        #expect(display.needsRefresh(group: 10, command: false, titleChanged: false, status: .done))
        event(.done, visible: true)
        #expect(!display.needsRefresh(group: 10, command: false, titleChanged: false, status: .done))
    }
}
#endif
