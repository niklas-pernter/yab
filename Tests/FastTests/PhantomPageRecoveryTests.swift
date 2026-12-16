#if PHANTOM_RUST
import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomPageRecoveryTests {
    @Test func crashHistoryIsBoundToOneWindowAndOnlyCountsIsolatedLosses() {
        let one = PhantomPageRecovery.History(), two = PhantomPageRecovery.History()
        let tab = UUID()
        let crash = PageEnds.Ended(tab: nil, id: tab, reason: .crash)
        let memory = PageEnds.Ended(tab: nil, id: tab, reason: .memory)
        let requested = PageEnds.Ended(tab: nil, id: tab, reason: .requested)
        let other = PageEnds.Ended(tab: nil, id: UUID(), reason: .cpu)
        #expect(one.settle([crash, memory], now: 0).map(\.again) == [false, false])
        #expect(one.settle([crash, other], now: 10).map(\.again) == [false, false])
        #expect(one.settle([requested, memory], now: 59).map(\.again) == [false, true])
        #expect(two.settle([crash], now: 59).first?.again == false)
        #expect(one.settle([crash], now: 60).first?.again == false)
    }

    @Test func processStopAndCrashScreenOutrankAutomaticRecovery() {
        typealias Recovery = PhantomPageRecovery
        #expect(Recovery.termination(chromium: true) == .native)
        #expect(Recovery.termination(chromium: true, requested: true) == .reload)
        #expect(Recovery.termination(requested: true) == .gather)
        #expect(Recovery.termination(ending: true, outgrown: true) == .reload)
        #expect(Recovery.termination(outgrown: true) == .memoryStop)
        #expect(Recovery.termination(halting: true) == .halt)
        #expect(Recovery.termination(repeated: true, active: true) == .loop)
        #expect(Recovery.termination(repeated: false, active: true) == .reload)
        #expect(Recovery.termination(repeated: false, active: true, blank: true) == .stale)
    }

    @Test func aNewNavigationOrTerminationRevokesTheOldReadinessCallback() {
        _ = NSApplication.shared
        let tab = Tab(shy: true, later: WKWebsiteDataStore.nonPersistent(), factory: .webKitOnly)
        defer { tab.close() }
        tab.setAddressOptimistically(URL(string: "about:blank#old")!)
        _ = tab.page
        let first = PhantomPageRecovery.Request(tab)
        #expect(first.current(tab))
        tab.askedAt = 123
        #expect(!first.current(tab))
        let next = PhantomPageRecovery.Request(tab)
        tab.setAddressOptimistically(URL(string: "about:blank#new")!)
        #expect(!next.current(tab))
        let last = PhantomPageRecovery.Request(tab)
        #expect(last.current(tab))
        tab.supersedeRecovery()
        #expect(!last.current(tab))
    }

    @Test func selectingDuringTheGatheringWindowWaitsForTheCrashVerdict() throws {
        _ = NSApplication.shared
        let tab = Tab(shy: true, later: WKWebsiteDataStore.nonPersistent(), factory: .webKitOnly)
        defer { tab.close() }
        tab.setAddressOptimistically(URL(string: "about:blank#gather")!)
        _ = tab.page
        var delayed: (() -> Void)?
        let ends = PageEnds(later: { _, work in delayed = work })
        ends.ended(tab, reason: .memory)
        tab.stale = true
        let generation = tab.recoveryGeneration
        tab.revive()
        #expect(tab.stale && tab.recoveryGeneration == generation)
        let settle = try #require(delayed)
        settle()
        #expect(!ends.gathering && tab.settlingEnd == nil)
    }

    @Test func wakingRestoresHistoryWithoutOpeningTheAddressTwice() {
        let wait = PhantomPageRecovery.load(tries: 0, attached: false, waitForWindow: true, history: true, behind: false)
        #expect(wait.window && !wait.open && !wait.restore)
        let ready = PhantomPageRecovery.load(tries: wait.retry, attached: false, waitForWindow: false, history: true, behind: false)
        #expect(ready.restore && !ready.open && !ready.poll)
        let trailing = PhantomPageRecovery.load(tries: 0, attached: true, waitForWindow: false, history: true, behind: true)
        #expect(trailing.restore && trailing.open)
    }
}
#endif
