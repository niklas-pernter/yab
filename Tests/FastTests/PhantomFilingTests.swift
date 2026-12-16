#if PHANTOM_RUST
import Foundation
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomFilingTests {
    @Test func keepingAndReleasingAShellSplitPreserveIdentityAndStayAsleep() throws {
        try #require(Store.testing && Store.unitTests)
        let window = UUID(), browser = Browser(windowID: window)
        browser.takeOwnFolders()
        let store = WKWebsiteDataStore.nonPersistent()
        let tabs = (0..<6).map { i in
            let tab = Tab(later: store, factory: .webKitOnly)
            let url = i == 3 ? TerminalPage.url : URL(string: "https://filing.test/\(i)")!
            tab.restore(url: url, title: "Tab \(i)")
            browser.prepare(tab)
            return tab
        }
        defer {
            browser.folderBook.browser = nil
            browser.letGo()
            Session.settle()
            let suffix = browser.spaceID == Space.firstID ? "" : "-\(browser.spaceID.uuidString)"
            try? FileManager.default.removeItem(at: Store.file("session-window-\(window.uuidString)\(suffix).json"))
            Store.settings.removeObject(forKey: "window.\(window.uuidString).space")
        }
        tabs[0].kept = true
        browser.lay(tabs)
        let split = Pair(first: tabs[3].id, second: tabs[4].id, share: 0.61)
        browser.pairs = [split]
        let folder = Nest(name: "Sessions")
        browser.keepTabs([tabs[4], tabs[4]], in: folder, at: 0)
        #expect(browser.tabs.elementsEqual([3, 4, 0, 1, 2, 5].map { tabs[$0] }, by: { $0 === $1 }))
        #expect(browser.pairs == [split])
        #expect(tabs[3].nest === folder && tabs[4].nest === folder)
        browser.releaseTabs([tabs[3]])
        #expect(browser.tabs.elementsEqual([0, 3, 4, 1, 2, 5].map { tabs[$0] }, by: { $0 === $1 }))
        #expect(browser.pairs == [split])
        #expect(tabs[3].nest == nil && tabs[4].nest == nil)
        #expect(tabs[3].asleep && tabs[3].terminalSession == nil && !tabs[3].gone)
    }

    @Test func delayedDropCannotFileAReplacementOrDuplicateTheRequestedTab() throws {
        try #require(Store.testing)
        let world = NestedFoldersBrowserTests.world()
        defer { world.done() }
        let live = try #require(world.tabs["hn"])
        let stale = Tab(id: live.id, later: .nonPersistent(), factory: .webKitOnly)
        stale.restore(url: URL(string: "https://filing.test/stale")!, title: "Old instance")
        defer { stale.close() }
        let target = Nest(name: "Search", search: "Search")
        #expect(PhantomFiling.plan(.fileToday, in: world.browser, group: [stale], folder: target) == nil)
        let plan = try #require(PhantomFiling.plan(.fileToday, in: world.browser, group: [live, stale, live], folder: target))
        #expect(plan.members.count == 1)
        #expect(plan.members.first === live)
        #expect(plan.row.count == world.browser.tabs.count)
        #expect(!plan.row.contains { $0 === stale })
    }
}
#endif
