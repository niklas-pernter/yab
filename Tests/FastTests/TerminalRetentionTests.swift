import AppKit
import Testing
import WebKit
@testable import Fast

/// The object behind a terminal tab owns its process. Exercise the actual
/// close paths with sleeping tabs and check identity without starting a shell.
@MainActor @Suite(.serialized)
struct TerminalRetentionTests {
    private func tab(_ url: URL = TerminalPage.url) -> Tab {
        let tab = Tab(later: WKWebsiteDataStore.nonPersistent(), factory: .webKitOnly)
        tab.restore(url: url, title: "Fixture")
        return tab
    }

    private func world(_ run: (Browser, UUID, UUID) async throws -> Void) async throws {
        try #require(Store.unitTests && Store.testing && TerminalSpace.on)
        let keys = ["spaces", "pins.everySpace", "tidy.after"]
        let saved = keys.map { ($0, Store.settings.object(forKey: $0)) }
        Store.settings.set(true, forKey: "spaces")
        Store.settings.set(false, forKey: "pins.everySpace")
        Store.settings.set(3600, forKey: "tidy.after")
        let id = UUID(), browser = Browser(windowID: id)
        let home = Space(id: Space.firstID, name: "Home", icon: "🏠", ownSignIns: false)
        let work = Space(id: UUID(), name: "Work", icon: "🧪", ownSignIns: false, paint: SpacePaint(browser.prefs))
        var workspace = Space(id: UUID(), name: "Workspace", icon: TerminalSpace.icon, ownSignIns: false)
        workspace.workspace = true
        browser.spaces = [home, work, .terminal, workspace]
        browser.spaceID = work.id
        browser.parked = [home.id: Parked(tabs: [], active: nil)]
        browser.lay([])
        browser.activeID = nil
        defer {
            browser.letGo()
            Session.settle()
            for (key, value) in saved { Store.settings.set(value, forKey: key) }
            Store.settings.removeObject(forKey: "window.\(id.uuidString).space")
            for suffix in ["", "-\(work.id.uuidString)", "-\(workspace.id.uuidString)", "-\(Space.terminalID.uuidString)"] {
                try? FileManager.default.removeItem(at: Store.file("session-window-\(id.uuidString)\(suffix).json"))
            }
        }
        try await run(browser, work.id, workspace.id)
    }

    private func afterPreferencesChange() async {
        await withCheckedContinuation { continuation in
            DispatchQueue.main.async { continuation.resume() }
        }
    }

    @Test func disablingSpacesKeepsTerminalAndWorkspaceRows() async throws {
        try await world { browser, work, workspace in
            let shell = tab(), agent = tab(), page = tab(URL(string: "https://retention.test/")!)
            browser.lay([page])
            browser.parked[Space.terminalID] = Parked(tabs: [shell], active: shell.id)
            browser.parked[workspace] = Parked(tabs: [agent], active: agent.id)
            browser.prefs.usesSpaces = false
            await afterPreferencesChange()
            #expect(browser.spaceID == Space.firstID)
            #expect(browser.parked[work] == nil && page.gone)
            #expect(browser.parked[Space.terminalID]?.tabs.first === shell)
            #expect(browser.parked[workspace]?.tabs.first === agent)
            #expect(browser.parked[workspace]?.active == agent.id)
            #expect(!shell.gone && !agent.gone)
        }
    }

    @Test func ordinarySpaceWithATerminalStaysLiveUntilReenabled() async throws {
        try await world { browser, work, _ in
            let shell = tab()
            browser.lay([shell])
            browser.prefs.usesSpaces = false
            await afterPreferencesChange()
            #expect(browser.spaceID == Space.firstID)
            #expect(browser.parked[work]?.tabs.first === shell)
            browser.prefs.usesSpaces = true
            // Keep the fixture in memory when the home row is left.
            browser.spaces[0].paint = SpacePaint(browser.prefs)
            browser.switchSpace(to: work)
            #expect(browser.tabs.first === shell && !shell.gone)
        }
    }

    @Test func stalePreferenceChangeDoesNotRedirectOrDropRows() async throws {
        try await world { browser, work, workspace in
            let shell = tab()
            browser.parked[workspace] = Parked(tabs: [shell], active: nil)
            browser.prefs.usesSpaces = false
            browser.prefs.usesSpaces = true
            await afterPreferencesChange()
            #expect(browser.spaceID == work)
            #expect(browser.parked[workspace]?.tabs.first === shell && !shell.gone)
        }
    }

    @Test func ageCleanupLeavesTerminalTabsAlone() async throws {
        try await world { browser, _, _ in
            let shell = tab(), page = tab(URL(string: "https://retention.test/old")!)
            browser.lay([shell, page])
            browser.ageForTidy(hours: 48)
            browser.tidy()
            #expect(page.gone)
            #expect(browser.tabs.first === shell && !shell.gone)
            #expect(!browser.canTidyNow)
        }
    }

    @Test func deletingAnApparentlyEmptyWorkspaceChecksOtherWindows() async throws {
        try await world { browser, _, workspace in
            let other = Browser(windowID: UUID())
            let window = NSWindow(contentRect: .zero, styleMask: .borderless, backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            BrowserWindows.shared.register(window, for: other)
            defer {
                BrowserWindows.shared.forgetForTests(other)
                window.close()
                other.letGo()
            }
            browser.parked[workspace] = Parked(tabs: [], active: nil)
            let slot = try #require(browser.spaces.first { $0.id == workspace })
            #expect(!browser.needsSpaceDeleteConfirmation(slot))
            let shell = tab()
            other.parked[workspace] = Parked(tabs: [shell], active: shell.id)
            #expect(browser.needsSpaceDeleteConfirmation(slot))
            #expect(!shell.gone)
        }
    }
}
