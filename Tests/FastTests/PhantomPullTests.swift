#if PHANTOM_RUST
import Foundation
import Testing
import WebKit
@testable import Fast

@MainActor
@Suite(.serialized, .spacesListAlone)
struct PhantomPullTests {
    @Test func onlyKeepInTheOwningTerminalWorkspace() throws {
        try #require(Store.testing && Store.unitTests && TerminalSpace.on)
        let saved = Spaces.read()
        let window = UUID()
        let home = Space(id: Space.firstID, name: "Home", icon: "🏠", ownSignIns: false)
        let work = Space(id: UUID(), name: "Code", icon: TerminalSpace.icon, ownSignIns: false, workspace: true)
        Spaces.write([home, .terminal, work])
        let browser = Browser(windowID: window)
        defer {
            browser.letGo()
            Spaces.write(saved)
            Session.settle()
            Session.erase(space: work.id)
            Spaces.pageCounts[work.id] = nil
            for suffix in ["", "-\(Space.terminalID.uuidString)"] {
                try? FileManager.default.removeItem(at: Store.file("session-window-\(window.uuidString)\(suffix).json"))
            }
            Store.settings.removeObject(forKey: "window.\(window.uuidString).space")
        }

        let store = WKWebsiteDataStore.nonPersistent()
        func tab(_ url: URL, shy: Bool = false) -> Tab {
            let made = Tab(shy: shy, later: store, factory: .webKitOnly)
            made.restore(url: url, title: "Test")
            return made
        }
        let link = try #require(URL(string: "https://github.com/example/project/pull/34"))
        let second = try #require(URL(string: "https://github.com/example/project/pull/35"))
        let ordinary = tab(TerminalPage.url)
        browser.lay([ordinary])
        browser.keepTerminalPull(link, from: ordinary)
        #expect(browser.tabs.count == 1)

        let source = tab(TerminalPage.url)
        let hidden = tab(TerminalPage.url, shy: true)
        let files = tab(try #require(URL(string: "https://github.com/EXAMPLE/project/pull/34/files#diff")))
        browser.parked[work.id] = Parked(tabs: [source, hidden, files], active: source.id)
        let original = browser.spaceID
        browser.keepTerminalPull(second, from: hidden)
        browser.keepTerminalPull(second, from: files)
        browser.keepTerminalPull(try #require(URL(string: "https://github.com.fake/o/r/pull/1")), from: source)
        #expect(browser.parked[work.id]?.tabs.count == 3)
        browser.keepTerminalPull(link, from: source)
        browser.keepTerminalPull(second, from: source)
        browser.keepTerminalPull(second, from: source)
        let parked = try #require(browser.parked[work.id])
        #expect(parked.tabs.count == 4)
        #expect(parked.tabs[0] === files && files.kept)
        let kept = parked.tabs[1]
        #expect(kept.kept && kept.home == second && kept.pending == second)
        #expect(kept.builtPage == nil)
        #expect(kept.label == "example/project #35")
        #expect(parked.active == source.id && browser.spaceID == original)
        #expect(browser.tabs.count == 1 && browser.tabs.first === ordinary)
        source.close()
        browser.keepTerminalPull(try #require(URL(string: "https://github.com/o/r/pull/8")), from: source)
        #expect(browser.parked[work.id]?.tabs.count == 4)
    }
}
#endif
