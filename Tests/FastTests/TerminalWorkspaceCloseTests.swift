import Combine
import Foundation
import Testing
import WebKit
@testable import Fast

@MainActor
@Suite(.serialized, .spacesListAlone)
struct TerminalWorkspaceCloseTests {
    @Test(arguments: [false, true])
    func closingWorkspacesKeepsTheNeighborAndParkedTerminals(spacesOn: Bool) async throws {
        try #require(Store.testing && Store.unitTests && TerminalSpace.on)
        let settings = Store.settings
        let keys = ["spaces", SharedPins.key, "spaces.erasing-soon"]
        let values = keys.map { ($0, settings.object(forKey: $0)) }
        let saved = Spaces.read()
        let window = UUID()
        let home = Space(id: Space.firstID, name: "Home", icon: "🏠", ownSignIns: false)
        let work = Space(id: UUID(), name: "Work", icon: "💼", ownSignIns: false)
        func workspace(_ name: String) -> Space {
            Space(id: UUID(), name: name, icon: TerminalSpace.icon, ownSignIns: false, workspace: true)
        }
        let first = workspace("First"), middle = workspace("Middle"), last = workspace("Last")
        settings.set(spacesOn, forKey: "spaces")
        settings.set(false, forKey: SharedPins.key)
        // The saved list can contain regular spaces between workspace marks.
        Spaces.write([home, .terminal, first, work, middle, last])
        let browser = Browser(windowID: window)
        defer {
            browser.letGo()
            Spaces.write(saved)
            Session.settle()
            for space in [first, middle, last, work] {
                Session.erase(space: space.id)
                Spaces.pageCounts[space.id] = nil
            }
            for suffix in ["", "-\(Space.terminalID.uuidString)"] {
                try? FileManager.default.removeItem(at: Store.file("session-window-\(window.uuidString)\(suffix).json"))
            }
            settings.removeObject(forKey: "window.\(window.uuidString).space")
            for (key, value) in values { settings.set(value, forKey: key) }
        }
        browser.switchSpace(to: middle.id)
        try #require(browser.spaceID == middle.id)
        let store = WKWebsiteDataStore.nonPersistent()
        let left = Tab(later: store, factory: .webKitOnly)
        let right = Tab(later: store, factory: .webKitOnly)
        left.restore(url: TerminalPage.url, title: "Left shell")
        right.restore(url: TerminalPage.url, title: "Right shell")
        browser.parked[first.id] = Parked(tabs: [left], active: nil)
        browser.parked[last.id] = Parked(tabs: [right], active: nil)
        var writes = [Bool]()
        let watch = browser.prefs.changes(\.usesSpaces).dropFirst().sink { writes.append($0) }
        defer { watch.cancel() }

        browser.closeWorkspace(middle)
        // A temporary change to the Spaces preference used to send the
        // window home and close every parked tab on the next queue turn.
        await withCheckedContinuation { continuation in
            DispatchQueue.main.async { continuation.resume() }
        }
        #expect(writes.isEmpty)
        #expect(browser.spaceID == first.id)
        #expect(browser.tabs.contains { $0 === left })
        #expect(browser.parked[last.id]?.tabs.first === right)
        #expect(!left.gone && !right.gone)
        #expect(browser.undoWindow())
        #expect(browser.spaceID == middle.id)

        // Closing a background workspace leaves the selected page alone.
        browser.switchSpace(to: first.id)
        browser.deleteSpace(middle.id)
        #expect(browser.spaceID == first.id)
        // A confirmed close of the first workspace lands on its parent.
        browser.deleteSpace(first.id)
        #expect(browser.spaceID == Space.terminalID)
        #expect(left.gone)
        #expect(browser.parked[last.id]?.tabs.first === right)
        #expect(!right.gone)
        #expect(writes.isEmpty)
    }
}
