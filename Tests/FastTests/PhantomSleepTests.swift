#if PHANTOM_RUST
import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomSleepTests {
    private func make(_ count: Int) -> [Tab] {
        _ = NSApplication.shared
        let store = WKWebsiteDataStore.nonPersistent()
        return (0..<count).map { i in
            let tab = Tab(later: store, factory: .webKitOnly)
            tab.touch(at: Date().addingTimeInterval(-Double(1000 + (17 * i) % 149)))
            return tab
        }
    }

    @Test func indexedSweepsTrackBothRowsAndShiftedRegistrations() throws {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        let row = make(115)
        browser.lay(Array(row.prefix(70)))
        for i in [70, 90] {
            let away = Space(id: UUID(), name: "Work", icon: "W", ownSignIns: false)
            browser.spaces.append(away)
            browser.parked[away.id] = Parked(tabs: Array(row[i..<(i + 20)]), active: row[i].id)
        }
        let core = browser.browserCore
        let now = AwakeClock.now
        func compare() throws {
            let all = browser.tabs + browser.parkedTabs
            let excluded = [row[7].id, row[90].id]
            let live = all.filter { !$0.asleep && $0.idle(at: now) >= 600 }
            let idle = live.filter { !$0.revisited && !excluded.contains($0.id) }
                .sorted { $0.idle(at: now) > $1.idle(at: now) }
            let actual = try #require(core.due(in: browser, now: now, wait: 600, pressure: false, excluding: excluded))
            let pressure = try #require(core.due(in: browser, now: now, wait: 600, pressure: true, excluding: []))
            #expect(actual.map(\.id) == idle.map(\.id))
            #expect(pressure.map(\.id) == live.map(\.id))
        }
        try compare()
        browser.lay([row[110]] + browser.tabs)
        row[78].touch()
        row[36].touch()
        row[18].visits = Browser.keepRevisited + 2
        row[94].visits = Browser.keepRevisited + 2
        row[50].restore(url: URL(string: "https://sleep.test/")!, title: "Restored")
        try compare()
        browser.lay(Array(browser.tabs.dropFirst()))
        row[94].visits = 1
        row[18].touch(at: .distantPast)
        try compare()
        #expect(core.rowBuilds == 1 && core.parkedBuilds == 1)
        browser.parked[UUID()] = Parked(tabs: [row[111]], active: row[111].id)
        #expect(core.due(in: browser, now: now, wait: 600, pressure: false, excluding: []) == nil)
        #expect(row.allSatisfy { $0.builtPage == nil })
    }

    @Test func childrenTrackOpenerChangesAndRecheckEachLiveSignIn() {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        let row = make(24)
        browser.lay(row)
        let core = browser.browserCore
        _ = browser.recentlyUsed()
        func waiting(_ tab: Tab) -> Bool {
            core.waitingChild(of: tab.id, in: browser.tabs) { $0.opener == tab.id && $0.waits(for: tab) }
        }
        row[19].opener = row[1].id
        row[10].opener = row[1].id
        row[10].scripted = .distantPast
        row[19].scripted = Date()
        #expect(waiting(row[1]))
        row[19].scripted = .distantPast
        #expect(!waiting(row[1]))
        browser.lay(Array(row.dropFirst()))
        row[19].opener = row[2].id
        row[19].scripted = Date()
        #expect(!waiting(row[1]))
        #expect(waiting(row[2]))
        row[19].opener = nil
        #expect(!waiting(row[2]))
        #expect(core.rowBuilds == 1)
    }

    @Test func onlyContestedTiersAskForProcessMemory() {
        let row = make(5)
        let recent = [row[4].id, row[3].id]
        var measured: [UUID] = []
        func pick(_ tabs: [Tab]) -> Tab? {
            PhantomTabPolicy.relief(tabs, recent: recent, now: AwakeClock.now,
                reason: { $0 === row[2] ? "a bench tab" : nil },
                weight: { measured.append($0.id); return $0 === row[1] ? 80 : 2 })
        }
        #expect(pick([]) == nil)
        #expect(pick(Array(row.suffix(2))) === row[3])
        #expect(pick(Array(row.suffix(3))) === row[2])
        row[1].visits = 20
        #expect(pick(row) === row[0])
        #expect(measured.isEmpty)
        row[1].visits = 1
        #expect(pick(row) === row[1])
        #expect(measured == [row[0].id, row[1].id])
    }

    @Test func cancellingAnAttemptCannotFinishItsReplacement() {
        let core = PhantomBrowserCore()
        let row = make(5)
        #expect(core.enqueueProbes(row))
        let old = core.takeProbe(width: 2)
        core.cancelProbes()
        #expect(core.enqueueProbes(row))
        let current = core.takeProbe(width: 1)
        #expect(old.token != current.token && old.slot == current.slot)
        #expect(!core.finishProbe(old.token))
        #expect(core.takeProbe(width: 1).token == 0)
        #expect(core.finishProbe(current.token))
        #expect(!core.takeProbe(width: 0).pending)
        #expect(core.takeProbe(width: 4).token == 0)
    }

    @Test func drainRechecksOpenRecentTabsAndChangesBetweenCallbacks() async throws {
        let id = UUID(), browser = Browser(windowID: id)
        let pressure = Pressure.forced, sleeps = browser.prefs.sleepsTabs
        defer {
            Pressure.forced = pressure
            browser.prefs.sleepsTabs = sleeps
            browser.stopWatching()
            for tab in browser.tabs { tab.close() }
            browser.letGo()
            try? FileManager.default.removeItem(at: Store.file("session-window-\(id.uuidString).json"))
        }
        let pages = (0..<4).map { browser.open(URL(string: "about:blank#queued\($0)")!, foreground: true) }
        for _ in 0..<150 where pages.contains(where: { $0.loading }) { try await Task.sleep(nanoseconds: 20_000_000) }
        try #require(pages.allSatisfy { !$0.loading && $0.builtPage != nil })
        browser.prefs.sleepsTabs = true
        Pressure.forced = 2
        browser.recent = []
        // Width one. The active page refuses synchronously and the queue
        // yields to the main loop before checking the remaining tickets.
        browser.idleQueue.schedule([pages[3], pages[0], pages[1], pages[2]], in: browser)
        browser.recent = (0..<Browser.keepRecent).map { _ in UUID() } + [pages[0].id]
        pages[1].touch(at: .distantPast)
        for _ in 0..<250 where !pages[2].asleep { try await Task.sleep(nanoseconds: 20_000_000) }
        #expect(pages.map(\.asleep) == [false, false, true, false])
    }

    /// Paired main-thread CPU comparisons on a warm window. Use identical
    /// live protections on both sides to isolate the cost of finding work.
    @Test func sweepCost() async throws {
        guard ProcessInfo.processInfo.environment["YAB_SLEEP_BENCH"] == "1" else { return }
        let id = UUID(), browser = Browser(windowID: id)
        defer {
            for tab in browser.tabs { tab.close() }
            browser.letGo()
            browser.stopWatching()
            try? FileManager.default.removeItem(at: Store.file("session-window-\(id.uuidString).json"))
        }
        let live = (0..<8).map { browser.open(URL(string: "about:blank#sweep\($0)")!, foreground: true) }
        for _ in 0..<150 where live.contains(where: { $0.loading }) { try await Task.sleep(nanoseconds: 20_000_000) }
        try #require(live.allSatisfy { !$0.loading && $0.builtPage != nil })
        let cold = make(504)
        for (i, tab) in cold.enumerated() {
            tab.restore(url: URL(string: "https://sleep.test/\(i)")!, title: "Restored")
            tab.touch(at: Date().addingTimeInterval(-24 * 3600))
        }
        browser.lay(live + cold)
        browser.recent = []
        for tab in live { tab.touch() }
        let now = AwakeClock.now, late = now + 24 * 3600
        let wait = Browser.usualSleepAfter
        func snapshot(_ time: Double) -> [Tab] {
            let used = browser.recentlyUsed()
            return PhantomTabPolicy.idle(browser.tabs + browser.parkedTabs, recent: used, wait: wait, now: time)
                .filter { browser.awake(because: $0) == nil }
        }
        func previousRelief() -> Tab? {
            let used = browser.recentlyUsed()
            let able = (browser.tabs + browser.parkedTabs).filter {
                !browser.passedOver.contains($0.id) && $0.idle(at: now) >= Browser.seenGrace
            }
            let shares = PageProcesses.shares()
            return PhantomTabPolicy.relief(able, recent: used, now: now, reason: { browser.awake(because: $0) }) {
                $0.builtPage.flatMap { shares?[ObjectIdentifier($0)] } ?? $0.weight
            }
        }
        func time() -> UInt64 {
            var stamp = timespec()
            precondition(clock_gettime(CLOCK_THREAD_CPUTIME_ID, &stamp) == 0)
            return UInt64(stamp.tv_sec) * 1_000_000_000 + UInt64(stamp.tv_nsec)
        }
        func measure(_ key: String, _ count: Int, _ before: () -> Int, _ after: () -> Int) {
            var samples = [[Double](), [Double]()]
            var totals = [0, 0]
            for iteration in 0..<26 {
                for variant in (iteration.isMultiple(of: 2) ? [0, 1] : [1, 0]) {
                    let start = time()
                    for _ in 0..<count { totals[variant] += variant == 0 ? before() : after() }
                    let ns = time() - start
                    if iteration >= 2 { samples[variant].append(Double(ns) / Double(count) / 1000) }
                }
            }
            #expect(totals[0] == totals[1])
            let medians = samples.map { sample -> Double in
                let sorted = sample.sorted()
                return (sorted[11] + sorted[12]) / 2
            }
            print("PHANTOM_SLEEP \(key) tabs=512 cpu_us before=\(medians[0]) after=\(medians[1])")
        }
        let eligible = snapshot(late)
        try #require(eligible.count == 7)
        #expect(eligible.map(\.id) == browser.idleTabs(within: wait, now: late).map(\.id))
        #expect(snapshot(now).isEmpty && browser.idleTabs(within: wait, now: now).isEmpty)
        #expect(previousRelief() == nil && browser.relief(now: now) == nil)
        measure("no_due", 16, { snapshot(now).count }, { browser.idleTabs(within: wait, now: now).count })
        measure("seven_due", 16, { snapshot(late).count }, { browser.idleTabs(within: wait, now: late).count })
        measure("no_relief", 8, { previousRelief() == nil ? 0 : 1 }, { browser.relief(now: now) == nil ? 0 : 1 })
        #expect(cold.allSatisfy { $0.asleep && $0.builtPage == nil })
    }
}
#endif
