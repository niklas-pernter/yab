#if PHANTOM_RUST
import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor
@Suite(.serialized)
struct PhantomCheckpointTests {
    @Test func fullSavePreservesVisitorsAtHome() {
        _ = NSApplication.shared
        let window = UUID(), home = UUID(), other = UUID()
        let browser = Browser(windowID: window)
        let here = browser.spaceID
        func page(_ name: String, from space: UUID? = nil, shy: Bool = false) -> Tab {
            let tab = Tab(shy: shy, later: .nonPersistent(), factory: .webKitOnly)
            tab.restore(url: URL(string: "https://checkpoint.test/" + name)!, title: name)
            tab.homeSpace = space
            return tab
        }
        let first = page("first"), second = page("second"), local = page("local")
        let visitor = page("visiting", from: home), hidden = page("private", from: home, shy: true)
        let away = page("away", from: other), last = page("last", from: home)
        defer {
            browser.stopWatching()
            for tab in browser.tabs + browser.parkedTabs { tab.close() }
            Session.settle()
            Session.erase(space: home)
            Session.erase(space: other)
            let suffix = here == Space.firstID ? "" : "-\(here.uuidString)"
            try? FileManager.default.removeItem(at: Store.file("session-window-\(window.uuidString)\(suffix).json"))
            Store.settings.removeObject(forKey: "window.\(window.uuidString).space")
        }
        browser.parked[home] = Parked(tabs: [first, second], active: second.id,
                                      pairs: [Pair(first: first.id, second: second.id)])
        browser.parked[other] = Parked(tabs: [], active: nil)
        browser.lay([visitor, hidden, local, away, last])
        browser.activeID = local.id
        func ids(_ id: UUID) -> [String] {
            Session.read(space: id, window: window).tabs.compactMap(\.id)
        }
        let expected = [first, second, visitor, last].map { $0.id.uuidString }
        Session.land { browser.writeSession(now: true) }
        #expect(ids(home) == expected)
        #expect(ids(other) == [away.id.uuidString])
        browser.flushSession()
        #expect(ids(home) == expected)
        #expect(ids(other) == [away.id.uuidString])
        #expect(ids(here) == [local.id.uuidString])
        let row = Session.read(space: home, window: window)
        #expect(row.front == 1)
        #expect(row.pairs?.first?.first == 0)
        #expect(row.pairs?.first?.second == 1)
        #expect(browser.parked[home]?.tabs.count == 2)
        #expect(browser.tabs[0] === visitor)
    }

    @Test func savedIndicesFollowPrivacyAndHandoffFiltering() {
        _ = NSApplication.shared
        let browser = Browser(windowID: UUID())
        func page(_ path: String, shy: Bool = false, bench: Bool = false) -> Tab {
            let tab = Tab(shy: shy, bench: bench, later: .nonPersistent(), factory: .webKitOnly)
            tab.restore(url: URL(string: "https://checkpoint.test/" + path)!, title: path)
            return tab
        }
        let privateTab = page("private", shy: true), worker = page("agent", bench: true)
        let live = page("live"), sharedPin = page("pin"), handoff = page("signin", bench: true)
        let session = Tab(later: .nonPersistent(), factory: .webKitOnly)
        session.restore(url: TerminalPage.url, title: "Terminal")
        let tabs = [sharedPin, privateTab, live, worker, session, handoff]
        defer {
            browser.stopWatching()
            for tab in tabs { tab.close() }
        }
        sharedPin.pin = "P"
        sharedPin.everywhere = UUID()
        handoff.handoff = "Sign in"
        let splits = [Pair(first: privateTab.id, second: worker.id),
                      Pair(first: live.id, second: handoff.id, share: 0.62)]
        let saved = browser.checkpointEntries(tabs, space: browser.spaceID, shared: false,
                                               active: handoff.id, pairs: splits)
        #expect(saved.pins)
        #expect(saved.entries.compactMap(\.id) == [live.id.uuidString, session.id.uuidString, handoff.id.uuidString])
        #expect(saved.front == 2)
        #expect(saved.pairs.count == 1)
        #expect(saved.pairs.first?.first == 0 && saved.pairs.first?.second == 2)
        #expect(saved.pairs.first?.share == 0.62)
        let pins = browser.checkpointEntries(tabs, space: Space.pinsID, shared: true,
                                              active: nil, pairs: splits)
        #expect(pins.entries.count == 1 && pins.entries.first?.id == sharedPin.everywhere?.uuidString)
        #expect(pins.list.isEmpty && pins.pairs.isEmpty && pins.front == nil)
        #expect(tabs.allSatisfy { $0.builtPage == nil })
    }

    @Test func outgoingWorkspaceCannotRecreateAClosedTerminal() {
        _ = NSApplication.shared
        let tab = Tab(later: .nonPersistent(), factory: .webKitOnly)
        tab.restore(url: TerminalPage.url, title: "Shell")
        tab.close()
        #expect(TerminalSession.of(tab) == nil)
        #expect(tab.terminalSession == nil)
    }

    @Test func onlyLocalShellIdentityIsSaved() throws {
        _ = NSApplication.shared
        let browser = Browser(windowID: UUID())
        let shell = Tab(later: .nonPersistent(), factory: .webKitOnly)
        let secret = Tab(shy: true, factory: .webKitOnly)
        let agent = Tab(bench: true, factory: .webKitOnly)
        let tabs = [secret, shell, agent]
        defer {
            browser.stopWatching()
            tabs.forEach { $0.close() }
        }
        for tab in tabs {
            tab.restore(url: URL(string: "yab://terminal/?ignored=payload")!, title: "Private output")
        }
        shell.pin = "T"
        let saved = browser.checkpointEntries(tabs, space: browser.spaceID, shared: false,
                                              active: shell.id, pairs: [])
        #expect(saved.entries.count == 1)
        let entry = try #require(saved.entries.first)
        #expect(entry.url == "yab://terminal")
        #expect(entry.title == "Terminal")
        #expect(entry.id == shell.id.uuidString)
        #expect(entry.shared != true)
        #expect(saved.list.isEmpty)
        #expect(!KeptEverywhere.listed(entry, today: true))
        #expect(browser.sessionEntry(shell, id: shell.id) == nil)
        #expect(!Session.writes(TerminalPage.url))
        let web = Session.Entry(url: "https://example.test", title: "Test", id: UUID().uuidString)
        let row = Session.Shape(tabs: [entry, web], active: 0,
                                pairs: [.init(first: 0, second: 1, share: 0.5)])
        let sync = SyncShapes.rows([browser.spaceID: row], orders: [:])
        #expect(sync.tabs.count == 1 && sync.pairs.isEmpty)
        #expect(sync.tabs[shell.id.uuidString] == nil)
        let key = PhantomShellLaunch.key(shell.id, profile: "A")
        #expect(key.count == 64)
        #expect(key == PhantomShellLaunch.key(shell.id, profile: "A"))
        #expect(key != PhantomShellLaunch.key(shell.id, profile: "B"))
        #expect(key != PhantomShellLaunch.key(secret.id, profile: "A"))
    }
}
#endif
