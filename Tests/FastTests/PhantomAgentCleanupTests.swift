#if PHANTOM_RUST
import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomAgentCleanupTests {
    @MainActor private final class World {
        let browser = Browser(windowID: UUID())
        let task = Agents.Session(id: UUID().uuidString, cli: "codex", name: "Cleanup", prompt: "", state: .done)
        var now: TimeInterval = 100
        var inspections: [(Bool?) -> Void] = []
        lazy var cleanup = AgentTabCleanup(
            browsers: { [unowned self] in [browser] },
            session: { [unowned self] id in id == task.id ? task : nil },
            clock: { [unowned self] in now }, choice: { .fifteenMinutes },
            inspect: { [unowned self] _, reply in inspections.append(reply) }, automatic: false)

        init() {
            browser.lay([])
            browser.activeID = nil
            task.ended = Date()
        }

        func tab(_ url: URL = URL(string: "https://agent.test/")!) -> Tab {
            let tab = Tab(bench: true, later: WKWebsiteDataStore.nonPersistent(), factory: .webKitOnly)
            tab.agent = task.id
            tab.restore(url: url, title: "Test")
            browser.lay(browser.tabs + [tab])
            return tab
        }

        func advance(_ seconds: TimeInterval = 900) {
            now += seconds
            cleanup.sweep()
        }

        func dispose() {
            for tab in browser.everyTab { tab.close() }
            if let id = browser.windowID {
                try? FileManager.default.removeItem(at: Store.file("session-window-\(id.uuidString).json"))
            }
        }
    }

    @Test func terminalBackedAgentTabIsNeitherInspectedNorPutToSleep() {
        let w = World()
        defer { w.dispose() }
        let shell = w.tab(TerminalPage.url)
        w.cleanup.schedule(w.task, immediate: true)
        w.advance(7200)
        #expect(w.inspections.isEmpty)
        #expect(w.browser.tabs.first === shell && !shell.gone)
        let idle = PhantomAgentCleanup.oldest([shell], now: Date().addingTimeInterval(1800), limit: 1, busy: 20)
        #expect(idle.isEmpty)
    }

    @Test func aVisitBetweenProbeAndReplyRestartsTheEntireWait() throws {
        let w = World()
        defer { w.dispose() }
        let tab = w.tab()
        w.cleanup.schedule(w.task)
        w.advance()
        try #require(w.inspections.count == 1)
        tab.visits += 1
        w.inspections.removeFirst()(false)
        #expect(!tab.gone && w.browser.tabs.first === tab)
        w.advance(899)
        #expect(w.inspections.isEmpty)
        w.advance(1)
        try #require(w.inspections.count == 1)
        w.inspections.removeFirst()(false)
        #expect(w.browser.tabs.isEmpty)
    }

    @Test func oldAnswerCannotConsumeNewRequestForTheSameTab() throws {
        let w = World()
        defer { w.dispose() }
        let tab = w.tab()
        w.cleanup.schedule(w.task)
        w.advance()
        try #require(w.inspections.count == 1)
        let stale = w.inspections.removeFirst()
        w.task.ended = Date().addingTimeInterval(1)
        w.cleanup.schedule(w.task)
        w.advance()
        try #require(w.inspections.count == 1)
        stale(false)
        #expect(w.browser.tabs.first === tab && !tab.gone)
        w.inspections.removeFirst()(false)
        #expect(w.browser.tabs.isEmpty)
    }

    @Test func duplicateWindowObservationCannotScheduleAnAmbiguousClose() {
        let w = World()
        defer { w.dispose() }
        let tab = w.tab(), scheduler = PhantomAgentCleanup()
        let candidate = PhantomAgentCleanup.Candidate(browser: w.browser, tab: tab, owner: w.task.id,
                                                     generation: UUID(), immediate: true, looked: false, blocked: false)
        let conflict = scheduler.scan([candidate, candidate], now: 0, interval: 900, sweep: true)
        #expect(conflict.isEmpty)
        #expect(scheduler.scan([candidate], now: 1, interval: 900, sweep: true).isEmpty)
        #expect(scheduler.scan([candidate], now: 901, interval: 900, sweep: true).count == 1)
    }
}
#endif
