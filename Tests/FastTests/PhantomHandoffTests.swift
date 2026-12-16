#if PHANTOM_RUST
import Foundation
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomHandoffTests {
    private func windows(_ body: (Browser, Browser) throws -> Void) throws {
        try #require(Store.testing && Store.unitTests)
        let a = Browser(windowID: UUID()), b = Browser(windowID: UUID())
        defer {
            a.letGo()
            b.letGo()
            Session.settle()
            for browser in [a, b] {
                guard let id = browser.windowID else { continue }
                let suffix = browser.spaceID == Space.firstID ? "" : "-\(browser.spaceID.uuidString)"
                try? FileManager.default.removeItem(at: Store.file("session-window-\(id.uuidString)\(suffix).json"))
                Store.settings.removeObject(forKey: "window.\(id.uuidString).space")
            }
        }
        try #require(a.spaceID == b.spaceID)
        try body(a, b)
    }

    private func tab(in browser: Browser, store: WKWebsiteDataStore, key: UUID? = nil, shell: Bool = false) -> Tab {
        let tab = Tab(later: store, factory: .webKitOnly)
        tab.restore(url: shell ? TerminalPage.url : URL(string: "https://handoff.test/")!, title: "Example")
        tab.kept = key != nil
        tab.keptKey = key
        browser.prepare(tab)
        return tab
    }

    @Test func explicitMoveCannotDestroyAnExistingPage() throws {
        try windows { source, destination in
            let store = WKWebsiteDataStore.nonPersistent(), key = UUID()
            let incoming = tab(in: source, store: store, key: key)
            let mirror = tab(in: destination, store: store, key: key)
            source.lay([incoming])
            destination.lay([mirror])
            destination.activeID = mirror.id
            let page = mirror.page
            let moved = BrowserWindows.shared.move(incoming, from: source, to: destination, announce: false)
            #expect(!moved)
            #expect(source.tabs.first === incoming && incoming.builtPage == nil)
            #expect(destination.active === mirror && mirror.builtPage === page && !mirror.gone)
        }
    }

    @Test func dormantShellTravelsByIdentityWithoutWakingEitherWindow() throws {
        try windows { source, destination in
            let store = WKWebsiteDataStore.nonPersistent()
            let mine = tab(in: source, store: store), other = tab(in: destination, store: store)
            let shell = tab(in: source, store: store, shell: true)
            source.lay([mine, shell])
            source.activeID = mine.id
            destination.lay([other])
            destination.activeID = other.id
            let stale = Tab(id: shell.id, later: store, factory: .webKitOnly)
            defer { stale.close() }
            #expect(!PhantomHandoff.transfer(stale, from: source, to: destination, selecting: false))
            #expect(PhantomHandoff.transfer(shell, from: source, to: destination, selecting: false))
            #expect(source.active === mine && destination.active === other)
            #expect(destination.tabs.last === shell && shell.delegate === destination)
            #expect(shell.asleep && !shell.gone && shell.terminalSession == nil && shell.builtPage == nil)
            #expect(mine.builtPage == nil && other.builtPage == nil)
        }
    }

    @Test func noAutomaticMatchBuildsOrReplacesUnrelatedPages() throws {
        try windows { source, destination in
            let store = WKWebsiteDataStore.nonPersistent(), key = UUID()
            let mine = tab(in: destination, store: store, key: key)
            let shell = tab(in: source, store: store, key: key, shell: true)
            let wrong = tab(in: source, store: .nonPersistent(), key: key)
            let unrelated = tab(in: source, store: store)
            destination.lay([mine])
            source.lay([unrelated, wrong, shell])
            #expect(!PhantomHandoff.handOff(mine, to: destination, windows: [source]))
            #expect([mine, unrelated, wrong, shell].allSatisfy { $0.asleep && !$0.gone && $0.builtPage == nil })
            #expect(shell.terminalSession == nil)
        }
    }
}
#endif
