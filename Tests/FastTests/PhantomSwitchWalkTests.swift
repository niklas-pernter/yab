#if PHANTOM_RUST
import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomSwitchWalkTests {
    private func window(_ count: Int, _ body: (Browser, [Tab]) throws -> Void) throws {
        try #require(Store.testing && Store.unitTests)
        _ = NSApplication.shared
        let window = UUID(), browser = Browser(windowID: window)
        let store = WKWebsiteDataStore.nonPersistent()
        let tabs = (0..<count).map { i in
            let tab = Tab(later: store, factory: .webKitOnly)
            tab.restore(url: i == count - 1 ? TerminalPage.url : URL(string: "https://switch.test/\(i)")!,
                        title: "Page \(i)")
            tab.touch(at: Date(timeIntervalSince1970: Double(count - i)))
            return tab
        }
        browser.lay(tabs)
        browser.activeID = tabs[0].id
        defer {
            browser.cancelSwitch()
            browser.letGo()
            for tab in tabs where !tab.gone { tab.close() }
            Session.settle()
            let suffix = browser.spaceID == Space.firstID ? "" : "-\(browser.spaceID.uuidString)"
            try? FileManager.default.removeItem(at: Store.file("session-window-\(window.uuidString)\(suffix).json"))
            Store.settings.removeObject(forKey: "window.\(window.uuidString).space")
        }
        try body(browser, tabs)
    }

    @Test func freezesTheOrderAcrossRowsAndResolvesOnlyTheVisibleHomes() throws {
        try window(133) { browser, tabs in
            let away = Space(id: UUID(), name: "Away", icon: "A", ownSignIns: false)
            browser.spaces.append(away)
            browser.lay(Array(tabs.prefix(30)))
            browser.parked[away.id] = Parked(tabs: Array(tabs.dropFirst(30)), active: tabs[30].id,
                                            pairs: [Pair(first: tabs[30].id, second: tabs[31].id)])
            let expected = try #require(browser.browserCore.recent(browser, all: true, limit: nil))
            let walk = PhantomSwitchWalk()
            walk.open(in: browser, all: true)
            #expect(walk.count == 132)
            #expect(walk.page(0..<5))
            #expect(walk.visible.count == 5 && walk.homes.isEmpty)
            #expect(!walk.page(0..<5))
            tabs[130].touch()
            browser.parked = [:]
            #expect(walk.page(130..<132))
            #expect(walk.visible.map(\.id) == expected.tabs.suffix(2).map(\.id))
            #expect(walk.homes.count == 2 && walk.homes[tabs[132].id]?.id == away.id)
            #expect(walk.order.map(\.id) == expected.tabs.map(\.id))
            #expect(tabs[132].builtPage == nil && tabs[132].terminalSession == nil)
            walk.end()
            #expect(walk.count == 0 && walk.visible.isEmpty && walk.homes.isEmpty)
        }
    }

    @Test func stalePicturesCannotDisplaceTheNextPageOrAReopenedWalk() throws {
        try window(13) { browser, tabs in
            let walk = PhantomSwitchWalk()
            walk.open(in: browser, all: false)
            #expect(walk.page(0..<5))
            let ticket = walk.request(1)
            #expect(ticket != 0 && walk.request(1) == 0)
            walk.drop(at: 1)
            #expect(walk.page(0..<5))
            #expect(walk.tile(at: 1) === tabs[2])
            let next = walk.request(1)
            #expect(!walk.settle(1, ticket))
            #expect(walk.request(1) == 0)
            walk.end()
            walk.open(in: browser, all: false)
            #expect(walk.page(0..<5))
            #expect(!walk.settle(1, next))
            #expect(walk.tile(at: 1) === tabs[1])
            walk.end()
        }
    }

    @Test(arguments: [false, true]) func aReplacementWithTheSameIDIsNeverClosedOrSelected(closing: Bool) throws {
        try window(7) { browser, tabs in
            browser.switchStep(1)
            let before = try #require(browser.switcher.picked)
            let replacement = Tab(id: before.id, later: .nonPersistent(), factory: .webKitOnly)
            replacement.restore(url: TerminalPage.url, title: "Replacement")
            browser.lay(tabs.map { $0 === before ? replacement : $0 })
            if closing { browser.closeSwitched() } else { browser.landSwitch() }
            #expect(browser.active === tabs[0])
            #expect(browser.tab(id: before.id) === replacement)
            #expect(!replacement.gone && replacement.terminalSession == nil && replacement.builtPage == nil)
        }
    }
}
#endif
