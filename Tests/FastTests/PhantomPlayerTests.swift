#if PHANTOM_RUST
import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomPlayerTests {
    private func window(_ body: (Browser, [Tab]) throws -> Void) throws {
        try #require(Store.testing && Store.unitTests)
        _ = NSApplication.shared
        let id = UUID(), browser = Browser(windowID: id)
        let store = WKWebsiteDataStore.nonPersistent()
        let tabs = (0..<5).map { index in
            let tab = Tab(later: store, factory: .webKitOnly)
            let url = index == 4 ? TerminalPage.url : URL(string: "https://player.test/\(index)")!
            tab.restore(url: url, title: "Page \(index)")
            return tab
        }
        let space = Space(id: UUID(), name: "Away", icon: "A", ownSignIns: false)
        browser.spaces.append(space)
        browser.lay(Array(tabs.prefix(3)))
        browser.activeID = tabs[0].id
        browser.parked[space.id] = Parked(tabs: Array(tabs.suffix(2)), active: tabs[3].id)
        defer {
            browser.letGo()
            Session.settle()
            let suffix = browser.spaceID == Space.firstID ? "" : "-\(browser.spaceID.uuidString)"
            try? FileManager.default.removeItem(at: Store.file("session-window-\(id.uuidString)\(suffix).json"))
            Store.settings.removeObject(forKey: "window.\(id.uuidString).space")
        }
        try body(browser, tabs)
        #expect(tabs[4].builtPage == nil && tabs[4].terminalSession == nil)
    }

    @Test func parkedMusicSurvivesFocusSplitAndFloatingChanges() throws {
        try window { browser, tabs in
            let player = browser.player
            let partner = tabs[1], local = tabs[2], parked = tabs[3]
            browser.pairs = [Pair(first: tabs[0].id, second: partner.id)]
            for tab in tabs.prefix(4) {
                tab.tune = Tune(title: tab.title, duration: 180, playing: true)
                player.heard(tab)
                player.restage(immediate: true)
            }
            #expect(player.all().map(\.id) == [local.id, parked.id])
            player.promote(parked.id)
            #expect(player.tab === parked)
            parked.floating = true
            player.restage()
            #expect(player.face == nil)
            player.restage(immediate: true)
            #expect(player.tab === local)
            parked.floating = false
            local.pretendCall(true)
            player.restage(immediate: true)
            #expect(player.tab === parked && player.face?.others.isEmpty == true)
            local.pretendCall(false)
            browser.pairs = []
            player.restage(immediate: true)
            #expect(player.all().map(\.id) == [parked.id, local.id, partner.id])
            #expect(browser.active === tabs[0])
        }
    }

    @Test func silentUpdatesAndLateReportsNeverResurrectRemovedSources() throws {
        try window { browser, tabs in
            let player = browser.player, parked = tabs[3]
            let core = browser.browserCore
            core.invalidateRow()
            core.invalidateParked()
            let builds = core.rowBuilds, away = core.parkedBuilds
            for _ in 0..<20 { player.restage() }
            #expect(core.rowBuilds == builds && core.parkedBuilds == away)
            parked.tune = Tune(title: "Music", playing: true)
            player.heard(parked)
            player.restage(immediate: true)
            #expect(player.tab === parked)
            let saved = browser.parked
            browser.parked = [:]
            player.restage()
            player.heard(parked)
            browser.parked = saved
            player.restage(immediate: true)
            #expect(player.face == nil)
        }
    }

    @Test func bridgeReusesOneDeadlineAndDropsExpiredPausedSources() throws {
        try window { browser, tabs in
            let playback = PhantomPlayer(), tab = tabs[2]
            tab.tune = Tune(title: "Music", playing: true)
            playback.heard(tab, now: 1)
            let first = playback.plan(in: browser, current: nil, now: 1, immediate: false)
            let second = playback.plan(in: browser, current: nil, now: 1.1, immediate: false)
            #expect(first.face == nil && first.deadline == second.deadline)
            #expect(abs(first.deadline - 1.41) < 0.001)
            let ready = playback.plan(in: browser, current: nil, now: 2, immediate: false)
            #expect(ready.face?.tab == tab.id && ready.deadline.isInfinite)
            tab.tune?.playing = false
            playback.heard(tab, now: 3)
            let held = playback.plan(in: browser, current: tab.id, now: 4, immediate: false)
            #expect(held.face?.tune.playing == false && held.deadline.isFinite)
            let done = playback.plan(in: browser, current: tab.id, now: 3 + Player.patience, immediate: false)
            #expect(done.clear && done.face == nil && done.deadline.isInfinite)
        }
    }
}
#endif
