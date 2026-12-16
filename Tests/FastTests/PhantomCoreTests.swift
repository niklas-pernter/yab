#if PHANTOM_RUST
import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor
struct PhantomCoreTests {
    private func makeTabs(_ count: Int) -> [Tab] {
        _ = NSApplication.shared
        let store = WKWebsiteDataStore.nonPersistent()
        return (0..<count).map { i in
            let tab = Tab(later: store, factory: .webKitOnly)
            tab.restore(url: URL(string: "https://core.test/\(i)")!, title: String(i))
            tab.touch(at: Date(timeIntervalSince1970: Double(i)))
            return tab
        }
    }

    @Test func closingUsesTheLiveSlotAfterAShiftAndRejectsDuplicateIDs() {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo() }
        let row = makeTabs(40)
        let core = browser.browserCore
        browser.lay(row)
        _ = core.place(in: row)
        let target = row[23]
        #expect(core.removalSlot(target.id, in: browser.tabs) == 23)
        browser.lay(Array(row.dropFirst(5)))
        #expect(core.removalSlot(target.id, in: browser.tabs) == 18)
        let copy = Tab(id: target.id, later: WKWebsiteDataStore.nonPersistent(), factory: .webKitOnly)
        browser.lay(browser.tabs + [copy])
        _ = core.place(in: browser.tabs)
        #expect(core.removalSlot(target.id, in: browser.tabs) == nil)
    }

    @Test func pageCallbacksFollowSplicesDiscardsAndReplacements() throws {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo() }
        var row = makeTabs(128)
        browser.lay(row)
        let owner = row[92]
        let original = owner.page
        let web = try #require(original.webKit)
        for _ in 0..<5 {
            #expect(browser.tab(owning: original) === owner)
            #expect(browser.tab(for: web) === owner)
        }
        let core = browser.browserCore
        let builds = core.rowBuilds
        #expect(builds > 0)
        row.insert(contentsOf: makeTabs(3), at: 2)
        browser.lay(row)
        #expect(browser.currentSlot(of: owner) == 95)
        #expect(browser.tab(owning: original) === owner)
        owner.unbuildForEngineTest()
        #expect(browser.tab(owning: original) == nil)
        let second = owner.page
        #expect(browser.tab(owning: second) === owner)
        #expect(core.rowBuilds == builds)
        #expect(row.filter { $0.builtPage != nil }.count == 1)

        let replacement = Tab(id: owner.id, later: WKWebsiteDataStore.nonPersistent(), factory: .webKitOnly)
        row[95] = replacement
        browser.lay(row)
        defer { owner.close() }
        for _ in 0..<5 {
            #expect(browser.tabAnywhere(id: owner.id) === replacement)
            #expect(browser.spaceHolding(owner) == nil)
            #expect(browser.tab(owning: second) == nil)
        }
        #expect(replacement.builtPage == nil)
    }

    @Test func parkedCallbacksRespectTransfersSharedPinsAndOutsidePages() {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo() }
        let away = Space(id: UUID(), name: "Work", icon: "W", ownSignIns: false)
        browser.spaces.append(away)
        browser.lay(makeTabs(48))
        let row = makeTabs(128)
        let owner = row[81]
        browser.parked[away.id] = Parked(tabs: row, active: owner.id)
        let core = browser.browserCore
        for _ in 0..<6 {
            #expect(browser.tabAnywhere(id: owner.id) === owner)
            #expect(browser.spaceHolding(owner) == away.id)
        }
        let builds = core.parkedBuilds
        #expect(builds > 0)
        let page = owner.page
        #expect(browser.tab(owning: page) === owner)
        owner.unbuildForEngineTest()
        #expect(browser.tab(owning: page) == nil)
        let second = owner.page
        #expect(browser.tab(owning: second) === owner)
        #expect(core.parkedBuilds == builds)

        let copy = Tab(id: owner.id, later: WKWebsiteDataStore.nonPersistent(), factory: .webKitOnly)
        browser.parked[Space.pinsID] = Parked(tabs: [copy], active: copy.id)
        let first = browser.parked.values.flatMap(\.tabs).first { $0.id == owner.id }
        for _ in 0..<5 {
            #expect(browser.tabAnywhere(id: owner.id) === first)
            #expect(browser.spaceHolding(copy) == Space.pinsID)
            #expect(browser.spaceHolding(owner) == away.id)
            #expect(browser.tab(owning: second) === owner)
        }
        browser.outside = [owner]
        browser.parked[away.id]?.tabs.remove(at: 81)
        #expect(browser.tab(owning: second) === owner)
        #expect(browser.spaceHolding(owner) == nil)
        #expect(browser.tabAnywhere(id: owner.id) === copy)
        browser.outside = []
        #expect(browser.tab(owning: second) == nil)
        browser.lay(browser.tabs + [owner])
        #expect(browser.tab(owning: second) === owner)
        #expect(browser.tabAnywhere(id: owner.id) === owner)
        #expect(browser.spaceHolding(owner) == browser.spaceID)
        #expect(row.filter { $0.builtPage != nil }.count == 1)
    }

    @Test func gatheredIDsSurviveReorderAndReconcileWithoutWakingTabs() {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        let row = makeTabs(96)
        browser.lay(row)
        browser.activeID = row[75].id
        browser.extend(to: row[8])
        #expect(browser.chosen.map(\.id) == row[8...75].map(\.id))
        #expect(browser.chosenCount == 68)
        browser.lay(Array(row[..<16]) + Array(row[64...]))
        #expect(browser.chosenCount == 20)
        #expect(browser.gathered.count == 20)
        let expected = (Array(row[8..<16]) + Array(row[64...75])).reversed().map(\.id)
        browser.lay(Array(browser.tabs.reversed()))
        #expect(browser.chosen.map(\.id) == expected)
        browser.extend(to: row[30]) // Removed before the click arrived.
        #expect(browser.chosen.map(\.id) == expected)
        browser.pickAll()
        #expect(browser.chosen.map(\.id) == browser.tabs.map(\.id))
        #expect(browser.active === row[75])
        #expect(row.allSatisfy { $0.builtPage == nil })
    }

    @Test func bulkPlansReadCurrentAgentCallAndSplitState() {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        let row = makeTabs(12)
        let agent = Agents.shared.attach(name: "Bulk tab test")
        agent.sealed = true
        defer { agent.sealed = false; Agents.shared.detach(agent.id) }
        row[0].pin = "P"
        row[1].kept = true
        row[2].agent = agent.id
        row[3].pretendCall(true)
        browser.lay(row)
        browser.activeID = row[4].id
        browser.pairs = [Pair(first: row[4].id, second: row[5].id),
                         Pair(first: row[7].id, second: row[8].id)]
        let group = [row[10], row[8]]
        #expect(browser.sideCloseTargets(group, before: true).map(\.id) == [row[6].id])
        #expect(browser.sideCloseTargets(group, before: false).map(\.id) == [row[11].id])
        let others = browser.browserCore.closeTargets([row[4]], in: browser.tabs)
        #expect(others.map(\.id) == [0, 1, 5, 6, 7, 8, 9, 10, 11].map { row[$0].id })
        browser.pickAll()
        #expect(!browser.gathered.contains(row[2].id))
        browser.pairs = []
        row[6].kept = true
        row[3].pretendCall(false)
        agent.sealed = false
        let refreshed = browser.sideCloseTargets(group, before: true)
        #expect(refreshed.map(\.id) == [2, 3, 5, 7].map { row[$0].id })
        #expect(row.allSatisfy { $0.builtPage == nil })
    }

    @Test func replacingATabDetachesItsOldRegistration() throws {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        var tabs = makeTabs(48)
        browser.lay(tabs)
        browser.activeID = tabs[3].id
        let core = browser.browserCore
        let old = tabs[5]
        let first = try #require(core.recent(browser, all: false, limit: 4))
        #expect(first.tabs.map(\.id) == [3, 47, 46, 45].map { tabs[$0].id })
        old.touch()
        #expect(core.recent(browser, all: false, limit: 2)?.tabs.last === old)
        #expect(core.rowBuilds == 1)
        let replacement = Tab(id: old.id, later: WKWebsiteDataStore.nonPersistent(), factory: .webKitOnly)
        replacement.touch(at: .distantPast)
        tabs[5] = replacement
        browser.lay(tabs)
        #expect(core.find(old.id, in: browser.tabs) == 5)
        _ = browser.recentTabs()
        old.touch(at: .distantFuture)
        #expect(core.recent(browser, all: false, limit: 2)?.tabs.last === tabs[47])
        replacement.touch()
        #expect(core.recent(browser, all: false, limit: 2)?.tabs.last === replacement)
        #expect(core.rowBuilds == 2)
    }


    @Test func parkedRowsAndSplitsStayInSyncAcrossWindows() throws {
        let first = Browser(windowID: UUID())
        let second = Browser(windowID: UUID())
        defer {
            first.letGo()
            first.stopWatching()
            second.letGo()
            second.stopWatching()
        }
        let row = makeTabs(8)
        let away = Space(id: UUID(), name: "Work", icon: "📚", ownSignIns: false)
        first.spaces.append(away)
        first.lay(Array(row.prefix(4)))
        first.activeID = row[0].id
        first.parked[away.id] = Parked(tabs: Array(row.suffix(4)), active: row[7].id)
        second.lay(Array(row.suffix(4)))
        second.activeID = nil
        let core = first.browserCore
        let initial = try #require(core.recent(first, all: true, limit: nil))
        #expect(initial.tabs.map(\.id) == [0, 7, 6, 5, 4, 3, 2, 1].map { row[$0].id })
        #expect(initial.homes[row[5].id]?.id == away.id)
        _ = second.recentTabs()
        row[4].touch()
        #expect(second.recentTabs().tabs.first === row[4])
        #expect(core.recent(first, all: true, limit: 2)?.tabs.last === row[4])
        row[4].guest = "agent"
        #expect(core.recent(first, all: true, limit: 2)?.tabs.last === row[7])
        row[7].kept = true
        #expect(core.recent(first, all: true, limit: 2)?.tabs.last === row[6])
        first.pairs = [Pair(first: row[1].id, second: row[2].id)]
        #expect(core.recent(first, all: false, limit: nil)?.tabs.map(\.id) == [0, 3, 2].map { row[$0].id })
        #expect(core.parkedBuilds == 1)
        first.parked[away.id] = nil
        #expect(core.recent(first, all: true, limit: nil)?.tabs.count == 3)
        #expect(core.parkedBuilds == 2)
    }

    @Test func indexedPreviewAndRecencyMatchFullSnapshotsAfterChanges() throws {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        var row = makeTabs(72)
        let store = WKWebsiteDataStore.nonPersistent()
        for i in stride(from: 0, to: row.count, by: 3) {
            row[i] = Tab(later: store, factory: .webKitOnly)
        }
        browser.lay(row)
        let core = browser.browserCore
        for turn in 0..<48 {
            let at = turn * 17 % row.count
            if turn % 11 == 0 {
                row.swapAt(at, (at + 1) % row.count)
                browser.lay(row)
            }
            browser.activeID = row[at].id
            row[(at + 2) % row.count].kept.toggle()
            row[at].touch(at: Date(timeIntervalSince1970: Double(100 + turn / 2)))
            let pair = Pair(first: row[at].id, second: row[(at + 6) % row.count].id)
            browser.pairs = turn.isMultiple(of: 2) ? [pair] : []
            let limit: Int? = turn.isMultiple(of: 3) ? nil : turn % 14
            let result = try #require(core.recent(browser, all: false, limit: limit))
            let reference = browser.snapshotRecentTabs(limit: limit)
            #expect(result.tabs.map(\.id) == reference.tabs.map(\.id))
            // Assigning a split moves its partner next to it immediately.
            // Compare both paths using that repaired window order.
            let current = browser.tabs
            if turn.isMultiple(of: 2) {
                let left = try #require(current.firstIndex { $0.id == pair.first })
                let right = try #require(current.firstIndex { $0.id == pair.second })
                #expect(abs(left - right) == 1)
            }
            let recent = [row[9].id, row[30].id, row[42].id]
            let activity = PhantomTabPolicy.lifecycle(current, active: browser.activeID, pair: pair, recent: recent)
            browser.recent = recent
            let near = core.near(current, active: browser.activeID, pair: pair)
            #expect(near == Set(current.indices.compactMap { activity[$0].nearby ? current[$0].id : nil }))
        }
        #expect(row.allSatisfy { $0.builtPage == nil })
    }

    @Test func sessionEncodingRemainsCompatibleWithCodable() throws {
        let plain = Session.Entry(url: "https://example.test/é?q=✓", title: "\u{0} \n\t\r\u{1F}\"\\🐚",
                                  pin: "", name: "Build", seen: 100.25, kept: false, visits: 200,
                                  id: UUID().uuidString, depth: 0.125, home: "https://home.test",
                                  homeTitle: "Home", shared: true, engine: "webKit")
        let nested = Session.Entry(url: "yab://terminal", title: "Session", folder: "root",
                                   folderName: "Tasks", folderOpen: false, folderColor: "blue")
        let shape = Session.Shape(tabs: [plain, nested], active: -1,
                                  pairs: [Session.Pair(first: 0, second: 1, share: 0.375)], nothingInFront: false)
        for saved in [shape, Session.Shape(tabs: [], active: 0),
                      Session.Shape(tabs: [nested], active: 0, pairs: [], nothingInFront: true)] {
            let data = try Session.encoded(saved)
            let expected = try JSONSerialization.jsonObject(with: JSONEncoder().encode(saved)) as? NSDictionary
            let actual = try JSONSerialization.jsonObject(with: data) as? NSDictionary
            #expect(actual != nil && actual == expected)
            let decoded = try JSONDecoder().decode(Session.Shape.self, from: data)
            #expect(decoded.front == saved.front)
            #expect(decoded.tabs.map(\.title) == saved.tabs.map(\.title))
        }
        var invalid = plain
        invalid.seen = .nan
        #expect(throws: (any Error).self) { try Session.encoded(.init(tabs: [invalid], active: 0)) }
    }

    @Test func commandAndBookmarkSearchPreserveWordAndUnicodeSemantics() throws {
        let prepared = Wording.Prepared(title: "Open Private Tab", words: "new incognito")
        #expect(prepared.score(" open pr ") == 3)
        #expect(prepared.score("tab pri") == 2.5)
        #expect(prepared.score("incog\ttab") == 1)
        #expect(prepared.score("ivate") == nil)
        #expect(Wording.score("cafe\u{301}", title: "Café", words: "") == 3)
        let link = Bookmark(title: "Documentation", url: "https://guide.test")
        let other = Bookmark(title: "Café", url: "https://guide.test")
        let folder = Bookmark(title: "Projects", children: [link, other])
        let index = PhantomBookmarkIndex()
        let result = try #require(index.matches([folder], revision: 0, words: ["umen", "guide"]))
        #expect(result(link.id) == true)
        #expect(result(folder.id) == false)
        #expect(result(other.id) == nil)
        var renamed = link
        renamed.title = "API"
        let changed = try #require(index.matches([renamed], revision: 1, words: ["umen", "guide"]))
        #expect(changed(link.id) == false)
        #expect(index.matches([link, renamed], revision: 2, words: ["api"]) == nil)
    }

    @Test func runtimePreservesJobIdentityAndBudgets() {
        let tabs = makeTabs(3)
        let core = PhantomBrowserCore()
        #expect(core.enqueueProbes([tabs[1]]))
        let running = core.takeProbe(width: 1)
        #expect(core.enqueueProbes(tabs + tabs))
        #expect(core.takeProbe(width: 1).token == 0)
        #expect(core.finishProbe(running.token))
        #expect(core.takeProbe(width: 2).slot == 0)
        let last = core.takeProbe(width: 2)
        #expect(last.slot == 2 && !last.pending)
        let ids = tabs.map(\.id)
        let moves = PhantomRuntime.moves(before: ids, now: [UUID(), ids[2], ids[0]])
        #expect(moves.map { $0.0 } == [0, 1])
        #expect(moves.map { $0.1 } == [ids[0], ids[2]])
        let surfaces = PhantomRuntime.residency([(1, 2, false), (3, 10, true), (2, 3, false)], minimum: 1, budget: 4)
        #expect(surfaces.map(\.slot) == [1, 2, 0])
        #expect(surfaces.map(\.hold) == [false, true, false])
        #expect(PhantomRuntime.pressure(level: 4, elapsed: 60, expiry: 60).reset)
        #expect(PhantomRuntime.gauge([.init(fraction: nil, got: 1)]) == nil)
        #expect(PhantomRuntime.gauge([.init(fraction: 0.333), .init(fraction: nil)]) == 0.335)
        let block = Filters.Rule(action: .block, filter: "a")
        let except = Filters.Rule(action: .allow, filter: "b")
        let body = [except, block, block, except, block].dropFirst()
        #expect(PhantomRuntime.partition(body, room: 7, tail: 1, cap: 3) == [4, 5])
        #expect(PhantomRuntime.partition(body, room: 7, tail: 3, cap: 3) == nil)
    }

    @Test func comparePersistentCoreWhenRequested() throws {
        guard ProcessInfo.processInfo.environment["YAB_TAB_BENCH"] == "1" else { return }
        let row = makeTabs(512)
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        browser.lay(row)
        browser.activeID = row[7].id
        let core = browser.browserCore
        _ = try #require(core.recent(browser, all: false, limit: nil))
        let entries = row.map { Session.Entry(url: "https://core.test/\($0.id)", title: "Browser \($0.id)",
                                             seen: $0.touched.timeIntervalSince1970, id: $0.id.uuidString) }
        let shape = Session.Shape(tabs: entries, active: 7)
        func measure(_ name: String, count: Int, before: (Int) throws -> Int, after: (Int) throws -> Int) throws {
            func sample(_ operation: (Int) throws -> Int) throws -> (Double, Int) {
                var sum = 0
                let start = DispatchTime.now().uptimeNanoseconds
                for i in 0..<count { sum &+= try operation(i) }
                return (Double(DispatchTime.now().uptimeNanoseconds - start) / 1e6 / Double(count), sum)
            }
            var old: [Double] = [], new: [Double] = []
            for i in 0...9 {
                let swap = i.isMultiple(of: 2)
                let a = try sample(swap ? after : before)
                let b = try sample(swap ? before : after)
                #expect(a.1 == b.1)
                if i > 0 {
                    old.append(swap ? b.0 : a.0)
                    new.append(swap ? a.0 : b.0)
                }
            }
            print("TAB_BENCH core-\(name) 512 tabs ms/call before=\(old.sorted()[4]) after=\(new.sorted()[4])")
        }
        for limit in [Int?.some(12), nil] {
            try measure(limit == nil ? "full" : "top12", count: 50, before: { _ in
                let result = browser.snapshotRecentTabs(limit: limit)
                return result.tabs.last!.id.hashValue ^ result.tabs.count
            }, after: { _ in
                let result = browser.recentTabs(limit: limit)
                return result.tabs.last!.id.hashValue ^ result.tabs.count
            })
        }
        try measure("session", count: 4, before: { _ in
            try JSONEncoder().encode(shape).isEmpty ? 0 : 1
        }, after: { _ in
            try Session.encoded(shape).isEmpty ? 0 : 1
        })
        #expect(core.rowBuilds == 1)
        #expect(row.allSatisfy { $0.builtPage == nil })
    }
}
#endif
