#if PHANTOM_RUST
import Foundation
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomNavigationPolicyTests {
    @Test func keyboardRequestsStopAtTheFirstReachableTabAndRecheckTheNextPress() {
        var inspected: [Int] = []
        var sealed = Set<Int>()
        var folded = false
        func key(_ origin: Int, _ direction: Int, limit: Int = 1) -> [Int] {
            inspected.removeAll(keepingCapacity: true)
            return PhantomNavigationPolicy.targets(count: 400, from: origin, direction: direction, limit: limit,
                place: { slot in
                    guard (2...80).contains(slot) else { return nil }
                    return Folders.Place(folder: "child", chain: ["parent"], shown: true, order: 0)
                }, sealed: { slot in
                    inspected.append(slot)
                    return sealed.contains(slot)
                }, open: { $0 != "parent" || !folded })
        }
        #expect(key(1, 1) == [2])
        #expect(inspected == [2])
        folded = true
        sealed = [0, 81, 399]
        #expect(key(1, 1) == [82])
        #expect(key(82, -1) == [1])
        #expect(key(1, -1) == [398])
        #expect(key(0, 0, limit: 0) == [398])
        #expect(key(0, 0, limit: 3) == [1, 82, 83])
        folded = false
        #expect(key(1, 1) == [2])
    }
    @Test func numberedDestinationsAndSteppingAgreeThroughClosedAncestors() {
        let places: [Folders.Place?] = [
            nil,
            Folders.Place(folder: "child", chain: ["shut", "child"], shown: true, order: 0),
            Folders.Place(folder: "", shown: false, order: 0, bare: true),
            Folders.Place(folder: "", shown: true, order: 0, bare: true),
            nil
        ]
        let snapshot = PhantomNavigationPolicy(count: places.count, place: { places[$0] },
                                               sealed: { $0 == 4 }, open: { $0 == "child" })
        #expect(snapshot.passed() == [false, true, true, false, true])
        #expect(snapshot.numberable() == [0, 3])
        #expect(Browser.stepped(from: 0, by: -1, skipping: snapshot.passed()) == 3)
        #expect(Browser.numbered(4, among: snapshot.numberable(), count: places.count) == 3)
        #expect(Browser.numbered(2, among: snapshot.numberable(), count: places.count) == nil)
    }

    @Test func nudgingASplitKeepsTheDormantShellAndRejectsAnOldDrag() throws {
        try #require(Store.testing && Store.unitTests)
        let window = UUID(), browser = Browser(windowID: window)
        browser.takeOwnFolders()
        let store = WKWebsiteDataStore.nonPersistent()
        let row = (0..<5).map { i in
            let tab = Tab(later: store, factory: .webKitOnly)
            tab.restore(url: i == 2 ? TerminalPage.url : URL(string: "https://navigate.test/\(i)")!, title: "Tab \(i)")
            browser.prepare(tab)
            return tab
        }
        let stale = Tab(id: row[2].id, later: store, factory: .webKitOnly)
        defer {
            stale.close()
            browser.folderBook.browser = nil
            browser.letGo()
            Session.settle()
            let suffix = browser.spaceID == Space.firstID ? "" : "-\(browser.spaceID.uuidString)"
            try? FileManager.default.removeItem(at: Store.file("session-window-\(window.uuidString)\(suffix).json"))
            Store.settings.removeObject(forKey: "window.\(window.uuidString).space")
        }
        row[0].pin = "P"
        browser.lay(row)
        let pair = Pair(first: row[2].id, second: row[3].id, share: 0.63)
        browser.pairs = [pair]
        browser.activeID = row[3].id
        browser.move(stale, to: 4)
        #expect(browser.tabs.map(\.id) == row.map(\.id))
        browser.nudge(-1)
        browser.nudge(-1)
        #expect(browser.tabs.elementsEqual([0, 2, 3, 1, 4].map { row[$0] }, by: { $0 === $1 }))
        browser.move(row[0], to: 4)
        browser.move(row[2], to: 4)
        #expect(browser.tabs.elementsEqual([0, 1, 4, 2, 3].map { row[$0] }, by: { $0 === $1 }))
        #expect(browser.pairs == [pair] && browser.activeID == row[3].id)
        #expect(row[2].asleep && !row[2].gone && row[2].terminalSession == nil)
    }

    @Test func largeClosuresRetainOnlyTheNewestBatchAndEmptyFolderUndo() throws {
        try #require(Store.testing && Store.unitTests)
        let world = NestedFoldersBrowserTests.world()
        defer { world.done() }
        let browser = world.browser
        let pages = (0..<30).map { (url: URL(string: "https://closed.test/\($0)")!, title: "Page \($0)") }
        let first = try #require(browser.rememberClosed(pages))
        let empty = UUID()
        browser.clearedEmptyFolders[empty] = (browser.spaceID, [Nest(name: "Empty")])
        browser.tidied = [first, empty]
        let latest = try #require(browser.rememberClosed(pages))
        #expect(browser.ghosts.count == pages.count)
        #expect(browser.ghosts.allSatisfy { $0.batch == latest })
        #expect(browser.tidied == [empty])
        browser.tidied.append(latest)
        browser.forgetGhosts(batch: latest)
        #expect(browser.ghosts.isEmpty && browser.tidied == [empty])
    }
}
#endif
