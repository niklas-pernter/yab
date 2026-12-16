#if PHANTOM_RUST
import AppKit
import Observation
import Testing
import WebKit
@testable import Fast

@MainActor
struct PhantomTransitionTests {
    private func makeTabs(_ count: Int) -> [Tab] {
        _ = NSApplication.shared
        let store = WKWebsiteDataStore.nonPersistent()
        return (0..<count).map { i in
            let tab = Tab(later: store, factory: .webKitOnly)
            tab.restore(url: URL(string: "https://move.test/\(i)")!, title: String(i))
            tab.touch(at: Date(timeIntervalSince1970: Double(i)))
            return tab
        }
    }

    @Test func insertionAndRemovalPreserveRegistrations() throws {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        var row = makeTabs(48)
        browser.lay(row)
        browser.activeID = row[1].id
        let core = browser.browserCore
        _ = try #require(core.recent(browser, all: false, limit: 5))
        let removed = row.remove(at: 9)
        browser.lay(row)
        let replacement = Tab(id: removed.id, later: WKWebsiteDataStore.nonPersistent(), factory: .webKitOnly)
        replacement.touch(at: .distantPast)
        row.insert(replacement, at: 2)
        browser.lay(row)
        removed.touch(at: .distantFuture)
        row[4].touch()
        #expect(browser.recentTabs().tabs[1] === row[4])
        #expect(core.rowBuilds == 1)
        #expect(core.rowEdits == 2)
        for (i, tab) in row.enumerated() { #expect(core.find(tab.id, in: row) == i) }
        #expect(row.allSatisfy { $0.builtPage == nil })
    }

    private final class Changed: @unchecked Sendable { var value = false }

    @Test func countObserversFollowTheRightFlagAndIndexLifetime() {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        let row = makeTabs(12)
        browser.lay(row)
        let core = browser.browserCore
        _ = core.place(in: row)
        let pins = Changed(), kept = Changed(), boundary = Changed()
        _ = withObservationTracking { browser.pinnedCount } onChange: { pins.value = true }
        _ = withObservationTracking { browser.keptCount } onChange: { kept.value = true }
        _ = withObservationTracking { browser.keptEnd } onChange: { boundary.value = true }
        row[1].kept = true
        #expect(kept.value && boundary.value)
        #expect(!pins.value)
        row[0].pin = "One"
        #expect(pins.value)
        let retired = Changed()
        _ = withObservationTracking { browser.keptCount } onChange: { retired.value = true }
        core.invalidateRow()
        #expect(retired.value)
        let direct = Changed()
        _ = withObservationTracking { browser.keptCount } onChange: { direct.value = true }
        row[1].kept = false
        #expect(direct.value)
        #expect(browser.keptEnd == 1)
    }

    @Test func dividerFollowsUnpinnedTabsIncludingOverlappingFlags() {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        let row = makeTabs(3)
        row[0].pin = "Pinned"
        row[1].kept = true
        browser.lay(Array(row.prefix(2)))
        let core = browser.browserCore
        _ = core.place(in: browser.tabs)
        #expect(core.showsLine == false)
        row[0].kept = true
        browser.lay(row)
        #expect(core.showsLine == true)
        #expect(browser.tabsLineChanged)
        row[0].kept = false
        row[2].kept = true
        #expect(core.showsLine == false)
        browser.lay(Array(row.prefix(2)))
        #expect(!browser.tabsLineChanged)
        #expect(core.rowBuilds == 1)
    }

    @Test func movesRetainRegistrationsAndReplacementsCannotInheritThem() {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        var row = makeTabs(64)
        browser.lay(row)
        let core = browser.browserCore
        _ = core.place(in: row)
        let moved = row.remove(at: 31)
        row.insert(moved, at: 0)
        browser.lay(row)
        browser.lay(row)
        moved.pin = "Pinned"
        row[1].kept = true
        moved.touch(at: .distantFuture)
        #expect(browser.pinnedCount == 1)
        #expect(browser.keptCount == 1)
        #expect(browser.keptEnd == 2)
        #expect(core.place(in: row) == 2)
        #expect(core.rowBuilds == 1)
        #expect(core.rowEdits == 1)
        for (i, tab) in row.enumerated() { #expect(core.find(tab.id, in: row) == i) }

        row[0] = Tab(id: moved.id, later: WKWebsiteDataStore.nonPersistent(), factory: .webKitOnly)
        row.swapAt(0, 2)
        browser.lay(row)
        #expect(core.place(in: row) == 1)
        #expect(core.rowBuilds == 2)
        moved.pin = nil
        moved.kept = true
        #expect(browser.pinnedCount == 0)
        #expect(browser.keptCount == 1)
        #expect(core.find(moved.id, in: row) == 2)
        #expect(core.rowBuilds == 2)
    }

    @Test func repeatedEditsPreservePlacementAndIdentity() throws {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        var row = makeTabs(64)
        let insertions = makeTabs(40)
        browser.lay(row)
        let core = browser.browserCore
        _ = browser.recentTabs()
        for turn in 0..<80 {
            let i = (turn * 37 + 13) % row.count
            if turn.isMultiple(of: 2) {
                let new = insertions[turn / 2]
                new.linkedFrom = row[max(0, i - 1)].id
                row.insert(new, at: i)
            } else {
                row.remove(at: i)
            }
            browser.lay(row)
            row[turn % row.count].kept.toggle()
            row[turn % row.count].touch()
            let parent = (turn * 3) % (row.count - 2)
            row[parent + 1].linkedFrom = row[parent].id
            row[parent + 2].linkedFrom = row[parent + 1].id
            let expected = Browser.linkLanding(source: parent, linkedFrom: row.map(\.linkedFrom),
                                               ids: row.map(\.id), keptEnd: browser.keptEnd)
            #expect(browser.linkLanding(from: row[parent]) == expected)
            #expect(core.place(in: row) == browser.keptEnd)
            #expect(core.place(in: row, atEnd: true) == row.count)
            let indexed = try #require(core.recent(browser, all: false, limit: nil))
            #expect(indexed.tabs.map(\.id) == browser.snapshotRecentTabs(limit: nil).tabs.map(\.id))
        }
        #expect(core.rowBuilds == 1)
        #expect(core.rowEdits == 80)
    }

    @Test func sourceEligibilityChangesWithoutBuildingPages() {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        let row = makeTabs(7)
        for child in row.dropFirst() { child.backLinkSource = row[0].id }
        row[0].backLinkSource = row[0].id
        row[1].kept = true
        row[2].pin = "test"
        browser.lay(row)
        #expect(row.map(\.backSourceAvailable) == [false, false, false, true, true, true, true])
        browser.lay(Array(row.dropFirst()))
        #expect(row.allSatisfy { !$0.backSourceAvailable && $0.builtPage == nil })
    }

    @Test func backSourcesFollowLiveReplacementsAndSmallWindows() {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        let row = makeTabs(42)
        let old = row[0], child = row[35], outsideChild = row[41]
        old.close()
        let replacement = Tab(id: old.id, later: WKWebsiteDataStore.nonPersistent(), factory: .webKitOnly)
        child.backLinkSource = old.id
        outsideChild.backLinkSource = old.id
        browser.lay(Array(row.dropLast()))
        #expect(!child.backSourceAvailable)
        browser.outside = [outsideChild, replacement]
        #expect(child.backSourceAvailable && outsideChild.backSourceAvailable)
        #expect(browser.backSource(for: child) === replacement)
        browser.lay(browser.tabs + [replacement])
        browser.outside = [outsideChild]
        #expect(browser.backSource(for: outsideChild) === replacement)
        #expect(child.backSourceAvailable && outsideChild.backSourceAvailable)
        browser.lay(Array(row.dropLast()))
        #expect(!child.backSourceAvailable && !outsideChild.backSourceAvailable)
        #expect(row.allSatisfy { $0.builtPage == nil })
    }

    @Test func batchedBackSourcesKeepOriginalSlotsWhenMovingBetweenWindows() {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        let row = makeTabs(40)
        for i in 0..<6 { row[30 + i].backLinkSource = row[i].id }
        browser.lay(Array(row[2..<34]))
        browser.outside = [row[34], row[0], row[35]]
        #expect(row[30...35].map(\.backSourceAvailable) == [true, false, true, true, true, true])
        browser.outside = [row[34], row[1], row[35]]
        #expect(row[30...35].map(\.backSourceAvailable) == [false, true, true, true, true, true])
        browser.lay(Array(row[10..<34]))
        #expect(row[30...35].map(\.backSourceAvailable) == [false, true, false, false, false, false])
    }

    @Test func transferPreservesWholeSubtreesAndRestrictsPartialPairs() {
        let row = makeTabs(10)
        let root = Nest(name: "root")
        let branch = Nest(name: "branch")
        branch.parent = root
        row[0].nest = root
        row[1].nest = branch
        row[2].nest = branch
        row[3].nest = root
        let pairs = [Pair(first: row[1].id, second: row[2].id), Pair(first: row[6].id, second: row[7].id)]
        let plan = PhantomTransitions.depart(row, pairs: pairs, picked: Set([0, 1, 5, 6].map { row[$0].id }),
                                             movable: { $0 !== row[7] }, shared: { $0 === row[5] })
        #expect(plan.moving.map(\.id) == [0, 1, 2, 6].map { row[$0].id })
        #expect(plan.places == [0, 1, 2, 6])
        #expect(plan.whole[row[0].id] == nil)
        #expect(plan.whole[row[1].id] === branch)
        #expect(plan.whole[row[2].id] === branch)
        #expect(plan.target == 0)
        #expect(plan.going == [pairs[0]])
        #expect(plan.alreadyPinned)
        #expect(branch.parent === root)
    }

    @Test func arrivalReplacesOnlyOrdinaryBlanksAndPreservesFront() {
        let row = makeTabs(8)
        let store = WKWebsiteDataStore.nonPersistent()
        let blank = Tab(later: store, factory: .webKitOnly)
        let agent = Tab(bench: true, later: store, factory: .webKitOnly)
        row[0].pin = "A"
        row[1].kept = true
        row[5].pin = "B"
        row[6].kept = true
        let existing = [row[0], blank, row[1], row[2], agent]
        let incoming = Array(row[3...])
        for top in [true, false] {
            let result = PhantomTransitions.arrival(existing, adding: incoming, active: row[2].id, top: top)
            let today = [row[3], row[4], row[7]]
            let expected = [row[0], row[5], row[1], row[6]] + (top ? today + [row[2], agent] : [row[2], agent] + today)
            #expect(result.row.elementsEqual(expected, by: { $0 === $1 }))
            #expect(result.active == row[2].id)
            #expect(result.blanks.count == 1 && result.blanks.first === blank)
        }
        #expect(PhantomTransitions.arrival(existing, adding: incoming, active: blank.id, top: true).active == row[3].id)
    }

    @Test func keyboardWalkAndSleepProtectionFollowDifferentOrders() {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        let row = makeTabs(16)
        browser.lay(Array(row.prefix(15)))
        browser.activeID = row[0].id
        browser.parked[UUID()] = Parked(tabs: [row[15]], active: row[15].id)
        browser.recent = []
        for i in [1, 5, 4, 0, 15, 4, 3] { browser.noteLeft(row[i].id) }
        #expect(browser.recentlyUsed() == [3, 4, 15, 5, 1].map { row[$0].id })
        browser.parked = [:]
        #expect(browser.recentlyUsed() == [3, 4, 5, 1].map { row[$0].id })
        browser.switchStep(1)
        defer { browser.cancelSwitch() }
        let frozen = browser.switcher.order.map(\.id)
        #expect(browser.switcher.at == 1 && frozen.count == 15)
        row[3].touch()
        browser.switcher.across = 4
        browser.switchMove(125)
        #expect(browser.switcher.at == 5)
        #expect(browser.switcher.visibleIndices == 5..<10)
        browser.switchMove(126)
        browser.switchStep(-1)
        #expect(browser.switcher.at == 0)
        browser.switchStep(-1)
        #expect(browser.switcher.at == 14)
        #expect(browser.switcher.order.map(\.id) == frozen)
    }

    @Test func closingHonorsSealsAndRepeatedClosesPreferTheOpener() {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        let row = makeTabs(24)
        browser.lay(row)
        let leaving = row[8]
        leaving.from = row[2].id
        func next(_ repeatClose: Bool, _ sealed: (Tab) -> Bool) -> Tab? {
            browser.browserCore.afterClose(in: browser.tabs, leaving: leaving, consecutive: repeatClose,
                                           mail: false, sealed: sealed)
        }
        #expect(next(false, { _ in false }) === row[23])
        #expect(next(false, { tab in !row.prefix(4).contains { $0 === tab } }) === row[3])
        #expect(next(true, { _ in false }) === row[2])
        row[2].kept = true
        #expect(next(true, { _ in false }) === row[7])
        #expect(next(true, { _ in true }) == nil)
    }

    @Test func compareTransitionsWhenRequested() {
        guard ProcessInfo.processInfo.environment["YAB_TAB_BENCH"] == "1" else { return }
        let row = makeTabs(512)
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        for i in row.indices where !i.isMultiple(of: 8) {
            row[i].linkedFrom = row[i - 1].id
            row[i].backLinkSource = row[i - 1].id
        }
        browser.lay(row)
        browser.activeID = row[1].id
        for i in 2..<17 { browser.noteLeft(row[i].id) }
        _ = browser.recentTabs()
        func measure(_ name: String, repetitions: Int, before: (Int) -> Int, after: (Int) -> Int) {
            func time(_ f: (Int) -> Int) -> (Double, Int) {
                var sum = 0
                let begin = DispatchTime.now().uptimeNanoseconds
                for i in 0..<repetitions { sum &+= f(i) }
                let elapsed = Double(DispatchTime.now().uptimeNanoseconds - begin)
                return (elapsed / Double(repetitions) / 1000, sum)
            }
            var prior: [Double] = [], current: [Double] = []
            for i in 0...9 {
                let swap = i.isMultiple(of: 2)
                let a = time(swap ? before : after)
                let b = time(swap ? after : before)
                #expect(a.1 == b.1)
                if i > 0 {
                    prior.append(swap ? a.0 : b.0)
                    current.append(swap ? b.0 : a.0)
                }
            }
            print("TAB_BENCH trans-\(name) 512 tabs us/call before=\(prior.sorted()[4]) after=\(current.sorted()[4])")
        }
        measure("link", repetitions: 50, before: { i in
            let source = row[(i * 29) % row.count]
            return Browser.linkLanding(source: browser.tabs.firstIndex { $0 === source },
                                       linkedFrom: browser.tabs.map(\.linkedFrom), ids: browser.tabs.map(\.id),
                                       keptEnd: browser.keptEnd)
        }, after: { i in browser.linkLanding(from: row[(i * 29) % row.count]) })
        measure("sleep-protection", repetitions: 50, before: { _ in
            let open = Set((browser.tabs + browser.parkedTabs).map(\.id))
            let ids = browser.recent.lazy.filter { $0 != browser.activeID && open.contains($0) }
            return Array(ids.prefix(Browser.keepRecent)).hashValue
        }, after: { _ in browser.recentlyUsed().hashValue })
        measure("sources", repetitions: 2, before: { _ in
            for tab in browser.tabs + browser.outside where tab.backLinkSource != nil {
                let available = browser.backSource(for: tab) != nil
                if tab.backSourceAvailable != available { tab.backSourceAvailable = available }
            }
            return row.filter(\.backSourceAvailable).count
        }, after: { _ in
            browser.refreshBackSources()
            return row.filter(\.backSourceAvailable).count
        })
        #expect(row.allSatisfy { $0.builtPage == nil })
    }
}
#endif
