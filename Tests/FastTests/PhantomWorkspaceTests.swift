#if PHANTOM_RUST
import AppKit
import Testing
import WebKit
import PhantomTabs
@testable import Fast

@MainActor
struct PhantomWorkspaceTests {
    private func tab(_ path: String? = nil, shy: Bool = false, bench: Bool = false) -> Tab {
        _ = NSApplication.shared
        let tab = Tab(shy: shy, bench: bench, later: .nonPersistent(), factory: .webKitOnly)
        if let path {
            tab.restore(url: URL(string: "https://example.test/" + path)!, title: path)
        }
        return tab
    }

    @Test func lifecycleDoesNotWakeRestoredRows() {
        let row = (0..<120).map { self.tab($0 < 96 ? String($0) : nil) }
        let split = Pair(first: row[102].id, second: row[103].id)
        let plan = PhantomTabPolicy.lifecycle(row, active: row[103].id, pair: split,
                                              recent: [row[1].id, row[110].id, row[111].id])
        #expect(plan.indices.filter { plan[$0].nearby } == [101, 102, 103, 104, 110])
        #expect(plan.filter { $0.tier == 3 }.count == 96)
        #expect(row.allSatisfy { $0.builtPage == nil })
    }

    @Test func returningToOrMovingAQueuedTabCancelsItsTicket() {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        let page = tab()
        browser.lay([page])
        page.delegate = browser
        let ticket = PhantomSleepQueue.Ticket(page)
        #expect(ticket.current(in: browser) === page)
        page.visits += 1
        #expect(ticket.current(in: browser) == nil)
        let again = PhantomSleepQueue.Ticket(page)
        page.touch(at: .distantPast)
        #expect(again.current(in: browser) == nil)
        let moved = PhantomSleepQueue.Ticket(page)
        page.delegate = nil
        #expect(moved.current(in: browser) == nil)
    }

    @Test func sharedOrPrivateTabsCannotLeadDuplicateGroups() {
        let first = tab("a?task=1#top"), second = tab("a?task=1#bottom")
        let leader = tab("a?task=1", shy: true), agent = tab("a?task=1", bench: true)
        let pin = tab("a?task=1"), query = tab("a?task=2")
        let visible = [leader, agent, first, second, query]
        let groups = PhantomWorkspace.duplicates(visible, shared: [pin])
        #expect(groups == [agent.id: first.id, second.id: first.id, pin.id: first.id])
        #expect(visible.allSatisfy { $0.builtPage == nil })
        let offered = [first, second, first, query, second]
        #expect(PhantomWorkspace.unique(offered).map(\.id) == [first.id, second.id, query.id])
    }

    @Test func lateGroupCannotClaimAReplacementUnderTheSameID() {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        let original = [tab("one"), tab("two"), tab("three")]
        let replacement = Tab(id: original[0].id, later: .nonPersistent(), factory: .webKitOnly)
        replacement.restore(url: URL(string: "https://example.test/other")!, title: "other")
        let current = [original[1], replacement, original[2]]
        browser.lay(current)
        browser.applyTidy([.init(name: "Stale", tabs: [0, 1])], of: original)
        #expect(browser.tabs.map(\.id) == current.map(\.id))
        #expect(current.allSatisfy { $0.nest == nil })
    }

    @Test func lateGroupingUsesCurrentOrderAndKeepsNewSplitsAndTerminals() throws {
        try #require(Store.testing)
        let id = UUID(), browser = Browser(windowID: id)
        browser.takeOwnFolders()
        defer {
            browser.folderBook.browser = nil
            browser.letGo()
            Session.settle()
            try? FileManager.default.removeItem(at: Store.file("session-window-\(id.uuidString).json"))
            Store.settings.removeObject(forKey: "window.\(id.uuidString).space")
        }
        let asked = (0..<8).map { tab("tidy-\($0)") }
        let terminal = tab()
        terminal.restore(url: TerminalPage.url, title: "Shell")
        // Everything changed while the model was working. Two tabs are
        // now a pair, two are retained and a new shell has appeared.
        asked[5].pin = "a"
        asked[6].kept = true
        let row = [5, 6, 2, 7, 4, 3, 0, 1].map { asked[$0] } + [terminal]
        row.forEach { browser.prepare($0) }
        browser.lay(row)
        let pair = Pair(first: asked[7].id, second: asked[4].id, share: 0.63)
        browser.pairs = [pair]
        browser.applyTidy([
            .init(name: "Solo", tabs: [2, 2, -1, 100]),
            .init(name: "Docs", tabs: [1, 0]),
            .init(name: "News", tabs: [3, 2, 1]),
            .init(name: "Unavailable", tabs: [4, 7, 5, 6]),
        ], of: asked)
        let expected = [5, 6, 2, 3, 0, 1, 7, 4].map { asked[$0] } + [terminal]
        #expect(browser.tabs.elementsEqual(expected, by: { $0 === $1 }))
        #expect(browser.tabs.compactMap { $0.nest?.name } == ["News", "News", "Docs", "Docs"])
        #expect(browser.pairs == [pair])
        #expect(!terminal.gone)
        #expect(browser.undoWindow())
        #expect(browser.tabs.elementsEqual(row, by: { $0 === $1 }))
        #expect(browser.pairs == [pair])
        #expect(browser.tabs.allSatisfy { $0.nest == nil })
    }

    @Test func sessionsOnlyPairAdmittedTabsAndRestoreAcrossGaps() throws {
        let ids = (0..<6).map { _ in UUID() }
        let input = [Pair(first: ids[0], second: ids[2]), Pair(first: ids[3], second: ids[4], share: 0.68)]
        let saved = PhantomWorkspace.save(input, active: ids[4], written: [ids[3], ids[0], ids[4]].map { PhantomID(bytes: $0.uuid) })
        #expect(saved.front == 2)
        let pair = try #require(saved.pairs.first)
        #expect(saved.pairs.count == 1 && pair.first == 0 && pair.second == 2)
        let made = [0: ids[3], 2: ids[4]]
        let invalid = [Session.Pair(first: 1, second: 0, share: 0.5),
                       Session.Pair(first: 2, second: 0, share: .infinity)]
        #expect(Pair.restore(invalid + [pair, pair], made: made) == [input[1]])
        #expect(PhantomWorkspace.save([], active: ids[5], written: ids.dropLast().map { PhantomID(bytes: $0.uuid) }).front == nil)
    }

    @Test func filtersKeepNonASCIIAndBoundaryRulesInOrder() {
        let originals = (0..<1050).map { "||host-\($0).example^" } + ["é##.banner", "||host-1.example^$badfilter", "a$urlskip=+https"]
        let list = "! leading\n[Adblock Plus]\n\t" + originals.joined(separator: " \r\n\t")
        var lines: [String] = []
        PhantomServices.filterLines(list) { line, bad, skip in
            #expect(bad == line.contains("badfilter"))
            #expect(skip == line.contains("urlskip="))
            lines.append(line)
        }
        #expect(lines == originals)
    }

    @Test func progressDoesNotFloodAndFinalBytesAreImmediate() {
        var meter = PhantomProgress()
        var published: [Int] = []
        for i in 0...10000 {
            if meter.pass(now: Double(i) / 10000, every: 0.05, received: Int64(i), total: 10000) {
                published.append(i)
            }
        }
        #expect(published.first == 0 && published.last == 10000 && published.count <= 21)
        let duplicate = meter.pass(now: 3, every: 0.05, received: 10000, total: 10000)
        let resumed = meter.pass(now: 3, every: 0.05, received: 10, total: -1)
        #expect(!duplicate && resumed)
    }

    @Test func crashAndProcessWindowsReset() {
        let kept = PhantomServices.crashes([1, 2, 55, 56, 57], now: 61, window: 60, limit: 3)
        #expect(kept == [56, 57, 61])
        let origin = Date(timeIntervalSinceReferenceDate: 10)
        var samples: [(at: Date, cpu: Double)] = [(origin, 10), (origin.addingTimeInterval(10), 16)]
        #expect(PhantomServices.overloaded(&samples, window: 10, share: 0.25))
        samples.append((origin.addingTimeInterval(20), 0.1))
        #expect(!PhantomServices.overloaded(&samples, window: 10, share: 0.25))
        #expect(samples.count == 1)
    }
}
#endif
