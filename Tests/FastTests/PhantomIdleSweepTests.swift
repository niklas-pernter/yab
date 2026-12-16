#if PHANTOM_RUST
import Foundation
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomIdleSweepTests {
    private func pages(_ count: Int) -> [Tab] {
        let store = WKWebsiteDataStore.nonPersistent()
        return (0..<count).map { _ in Tab(later: store, factory: .webKitOnly) }
    }

    @Test func aFreeOrdinaryPageAvoidsLowerTierProbesAndProcessReads() {
        let row = pages(6)
        defer { row.forEach { $0.close() } }
        row[1].visits = Browser.keepRevisited + 2
        row[2].pin = "P"
        row[3].restore(url: TerminalPage.url, title: "Shell")
        var calls: [UUID] = []
        var weights = 0
        let result = PhantomIdleSweep.relief(row, recent: [row[4].id], refused: [row[5].id], now: AwakeClock.now,
            reason: { calls.append($0.id); return nil },
            weight: { _ in weights += 1; return 1 })
        #expect(result === row[0])
        #expect(calls == [row[0].id])
        #expect(weights == 0)
        #expect(row[3].builtPage == nil && row[3].terminalSession == nil)
    }

    @Test func notificationFallbackReadsOnlyTheContestedProcessWeights() {
        let row = pages(5)
        defer { row.forEach { $0.close() } }
        row[1].visits = Browser.keepRevisited + 2
        row[2].visits = Browser.keepRevisited + 2
        var calls: [UUID] = []
        var weights: [UUID] = []
        let result = PhantomIdleSweep.relief(row, recent: [row[4].id], refused: [], now: AwakeClock.now,
            reason: { tab in
                calls.append(tab.id)
                if tab === row[0] { return "may send notifications" }
                if tab === row[3] { return "on a call" }
                return nil
            }, weight: { tab in
                weights.append(tab.id)
                return tab === row[1] ? 1 : 2
            })
        #expect(result === row[2])
        #expect(calls == [0, 3, 1, 2].map { row[$0].id })
        #expect(weights == [row[1].id, row[2].id])
    }

    @Test func oldestRecentRefusalTriesTheNextRecentPage() {
        let row = pages(3)
        defer { row.forEach { $0.close() } }
        var calls: [UUID] = []
        let result = PhantomIdleSweep.relief(row, recent: row.map(\.id), refused: [], now: AwakeClock.now,
            reason: { tab in
                calls.append(tab.id)
                return tab === row[2] ? "playing sound" : nil
            }, weight: { _ in Issue.record("Recent order needs no memory query"); return 0 })
        #expect(result === row[1])
        #expect(calls == [row[2].id, row[1].id])
    }

    @Test func timerNeverForwardsProtectedOrRefusedPagesToTheProbeQueues() {
        let row = pages(6)
        defer { row.forEach { $0.close() } }
        row[0].restore(url: TerminalPage.url, title: "Shell")
        row[1].kept = true
        row[2].pin = "P"
        row[3].visits = Browser.keepRevisited + 2
        var calls: [UUID] = []
        let result = PhantomIdleSweep.idle(row, split: true) { tab in
            calls.append(tab.id)
            return tab === row[4] ? "a window it opened is still open" : nil
        }
        #expect(calls == [row[4].id, row[5].id])
        #expect(result.local.map(\.id) == [row[5].id])
        #expect(result.chromium.isEmpty)
    }
}
#endif
