#if PHANTOM_RUST
import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor
struct PhantomFolderSlotTests {
    @Test func provisionalRowsAgreeWithSwiftAcrossFoldersSplitsAndBoundaries() throws {
        _ = NSApplication.shared
        let browser = Browser(windowID: UUID())
        let folders = Folders(emptiesFile: nil)
        let sidebar = browser.prefs.sidebar
        browser.prefs.sidebar = true
        defer {
            folders.browser = nil
            browser.prefs.sidebar = sidebar
            browser.letGo()
            browser.stopWatching()
        }
        let store = WKWebsiteDataStore.nonPersistent()
        let root = Nest(name: "Root"), inner = Nest(name: "Child")
        inner.parent = root
        let tabs = (0..<80).map { i in
            let tab = Tab(later: store, factory: .webKitOnly)
            tab.restore(url: URL(string: "https://slot.test/\(i)")!, title: "slot \(i)")
            tab.kept = i < 48
            if i < 8 { tab.nest = inner }
            else if i < 20 { tab.nest = root }
            return tab
        }
        browser.lay(tabs)
        browser.activeID = tabs[5].id
        browser.pairs = [Pair(first: tabs[6].id, second: tabs[7].id),
                         Pair(first: tabs[21].id, second: tabs[22].id)]
        folders.browser = browser
        let tail = Nest(name: "Trailing"), empty = Nest(name: "Empty"), today = Nest(name: "Today")
        tail.parent = inner
        empty.stand = Nest.Stand(before: tabs[20].id, after: tabs[0].id, next: tabs[21].id)
        today.ordinaryToday = true
        today.stand = Nest.Stand(before: tabs[61].id, after: nil, next: nil)
        folders.putEmpties([tail, empty, today])
        let standing = folders.stands(in: tabs).before
        #expect(standing[folders.run(tabs[20])]?.contains(where: { $0 === empty }) == true)

        let guises: [Folders.Guise?] = [nil, .init(kept: false, nest: nil), .init(kept: true, nest: nil),
                                       .init(kept: true, nest: inner.id), .init(kept: true, nest: empty.id)]
        for turn in 0..<30 {
            inner.open = turn % 3 != 0
            root.open = turn % 4 != 0
            folders.refresh()
            var order = browser.tabs
            let held = order.remove(at: (turn * 7) % order.count)
            order.insert(held, at: (turn * 11) % (order.count + 1))
            let guise = guises[turn % guises.count]
            let out = turn % 7 == 0 ? held.id : nil
            let joined = turn.isMultiple(of: 2)
            let moved: Set<UUID> = turn.isMultiple(of: 3) ? [] : [tabs[20].id, tabs[21].id]
            let kept: Set<UUID> = [tabs[50].id]
            let movedToday: Set<UUID> = [tabs[38].id]
            let expected = folders.swiftSlots(order, out: out, joined: joined, held: held.id, as: guise,
                                              moved: moved, kept: kept, today: movedToday)
            let actual = try #require(PhantomFolderSlots.plan(order, folders: folders, out: out, joined: joined,
                                                               held: held.id, guise: guise, moved: moved,
                                                               keptAs: kept, todayAs: movedToday))
            #expect(actual.tabs == expected.tabs, "tab slots on turn \(turn)")
            #expect(actual.folders == expected.folders, "folder slots on turn \(turn)")
        }
        #expect(tabs.allSatisfy { $0.builtPage == nil })
    }
}
#endif
