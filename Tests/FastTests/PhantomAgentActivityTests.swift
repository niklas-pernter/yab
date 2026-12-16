#if PHANTOM_RUST
import Foundation
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomAgentActivityTests {
    private let now = Date(timeIntervalSince1970: 1_800_000_000)

    private func session(_ state: Agents.State, _ name: String = "Codex") -> Agents.Session {
        Agents.Session(id: UUID().uuidString, cli: "external", name: name, prompt: "", state: state)
    }

    private func pages(_ count: Int) -> [Tab] {
        let store = WKWebsiteDataStore.nonPersistent()
        return (0..<count).map { i in
            let tab = Tab(later: store, factory: .webKitOnly)
            tab.restore(url: URL(string: "https://agents.test/\(i)")!, title: "Tab \(i)")
            tab.touch(at: now.addingTimeInterval(Double(i - count)))
            return tab
        }
    }

    @Test func workCountsDistinctSessionsAndTerminalRequestsTakePriority() {
        let tabs = pages(5)
        defer { tabs.forEach { $0.close() } }
        let run = session(.running)
        var activity = PhantomAgentActivity(for: .summary, now: now)
        activity.append(run, tab: tabs[0])
        activity.append(run, tab: tabs[1])
        activity.append(run, tab: nil)
        #expect(activity.shown() == .working("Codex"))
        activity.append(terminal: tabs[2], state: .working, message: nil)
        #expect(activity.shown() == .working("2 agents"))
        activity.append(terminal: tabs[3], state: .blocked, message: nil)
        #expect(activity.shown() == .asks(tabs[3]))
        activity.append(terminal: tabs[4], state: .blocked, message: nil)
        guard case .many(let count, let first)? = activity.shown() else {
            Issue.record("Expected two pending requests")
            return
        }
        #expect(count == 2 && first === tabs[3])
    }

    @Test func quietAttachmentsFollowBusyWorkersAndKeepOriginalTabOrder() {
        let tabs = pages(3)
        defer { tabs.forEach { $0.close() } }
        let quiet = session(.attached), busy = session(.attached)
        quiet.touched = now.addingTimeInterval(-AgentFeed.rests)
        busy.touched = quiet.touched.addingTimeInterval(1)
        var activity = PhantomAgentActivity(for: .workers, now: now)
        activity.append(quiet, tab: tabs[0])
        activity.append(busy, tab: tabs[1])
        activity.append(quiet, tab: tabs[2])
        activity.append(busy, tab: nil)
        let workers = activity.workers()
        #expect(workers.map(\.session.id) == [busy.id, quiet.id])
        #expect(workers.last?.tabs.map(\.id) == [tabs[0].id, tabs[2].id])
    }

    @Test func terminalRowsStayOpenAndCompletedSitesKeepTheNewestSession() {
        let tabs = pages(6)
        defer { tabs.forEach { $0.close() } }
        let first = session(.done), last = session(.done)
        tabs[2].restore(url: TerminalPage.url, title: "Terminal")
        var activity = PhantomAgentActivity(for: .lines, now: now)
        activity.append(first, tab: tabs[0])
        activity.append(last, tab: tabs[1])
        activity.append(last, tab: tabs[2])
        activity.append(terminal: tabs[3], state: .blocked, message: "Permission")
        activity.append(terminal: tabs[4], state: .working, message: nil)
        activity.append(terminal: tabs[5], state: .failed, message: nil)
        let lines = activity.lines()
        #expect(lines.map(\.part) == [.asks, .working, .earlier, .earlier, .earlier])
        #expect(lines.prefix(3).map(\.words) == ["Permission", "Working", "Couldn’t finish"])
        #expect(lines.flatMap(\.tabs).map(\.id) == [tabs[0].id, tabs[1].id])
        let site = lines.first { !$0.tabs.isEmpty }
        #expect(site?.tab === tabs[1] && site?.session === last)
        #expect(tabs.allSatisfy { $0.builtPage == nil && $0.terminalSession == nil })
    }

    @Test func queryMatchesARealTabOrATablessRoutineButNeverBoth() {
        let tabs = pages(2)
        defer { tabs.forEach { $0.close() } }
        let run = session(.running, "Agent")
        var activity = PhantomAgentActivity(for: .lines, query: "tab 1")
        activity.append(run, tab: tabs[0])
        activity.append(run, tab: tabs[1])
        #expect(activity.lines().compactMap(\.tab?.id) == [tabs[1].id])
        var byName = PhantomAgentActivity(for: .lines, query: "agent")
        byName.append(run, tab: nil)
        #expect(byName.lines().first?.session === run)
        // The title matches, but this run has an actual tab outside the filter.
        tabs[0].restore(url: URL(string: "https://other.test/")!, title: "Page")
        byName.append(run, tab: tabs[0])
        #expect(byName.lines().isEmpty)
    }
}
#endif
