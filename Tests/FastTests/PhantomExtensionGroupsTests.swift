#if PHANTOM_RUST
import Foundation
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomExtensionGroupsTests {
    private func tabs(_ count: Int) -> [Tab] {
        let store = WKWebsiteDataStore.nonPersistent()
        return (0..<count).map { i in
            let tab = Tab(later: store, factory: .webKitOnly)
            tab.restore(url: i == 2 ? TerminalPage.url : URL(string: "https://groups.test/\(i)")!, title: "Tab \(i)")
            return tab
        }
    }

    private func snapshot(_ row: [Tab], current: [Tab]? = nil) -> PhantomExtensionGroups.Snapshot {
        PhantomExtensionGroups.Snapshot(row, current: current, id: ExtensionGroups.id(of:)) { id, nest in
            .init(id: id, title: nest.name, color: "blue", collapsed: !nest.open)
        }
    }

    @Test func filteredTabsDoNotMoveParkedGroupsIntoTheForeground() throws {
        let row = tabs(5)
        defer { row.forEach { $0.close() } }
        for i in [0, 3, 4] { row[i].nest = Nest(name: String(i)) }
        let offered = [row[0], row[3], row[4]]
        let current = Array(row.prefix(3))
        let listener = PhantomExtensionGroups()
        _ = listener.update(snapshot(offered), seed: true)
        let change = snapshot(offered, current: current)
        #expect(change.visible == 1)
        #expect(listener.update(change) == nil)
        let fresh = try #require(listener.update(snapshot([row[0], row[4], row[3]])))
        #expect((fresh["e"] as? [[Any]])?.isEmpty == true)
        #expect((fresh["t"] as? [[Int]])?.isEmpty == true)
    }

    @Test func extensionListenerPreservesGroupAndTabIdentityAcrossMovesAndChanges() throws {
        try #require(Store.testing)
        let row = tabs(4)
        defer { row.forEach { $0.close() } }
        let a = Nest(name: "A"), b = Nest(name: "B")
        let groupA = ExtensionGroups.id(of: a.id), groupB = ExtensionGroups.id(of: b.id)
        row[0].nest = a
        row[1].nest = b
        let listener = PhantomExtensionGroups()
        _ = listener.update(snapshot(row), seed: true)
        let quiet = listener.update(snapshot(row))
        #expect(quiet == nil)
        let reordered = [row[1], row[0], row[2], row[3]]
        let moved = try #require(listener.update(snapshot(reordered), called: groupA))
        let events = try #require(moved["e"] as? [[Any]])
        #expect(events.compactMap { $0.first as? String } == ["onMoved"])
        #expect((events[0][1] as? [String: Any])?["id"] as? Int == groupA)
        #expect((moved["t"] as? [[Int]])?.isEmpty == true)
        a.name = "Renamed"
        row[1].nest = nil
        row[2].nest = a
        let changed = try #require(listener.update(snapshot(reordered)))
        let next = try #require(changed["e"] as? [[Any]])
        #expect(next.compactMap { $0.first as? String } == ["onUpdated", "onRemoved"])
        #expect((next[1][1] as? [String: Any])?["id"] as? Int == groupB)
        #expect(changed["t"] as? [[Int]] == [[0, -1], [2, groupA]])
        #expect(row.allSatisfy { $0.asleep && $0.builtPage == nil && $0.terminalSession == nil })
    }

    @Test func todayGroupRejectsSplittingAnotherFolderWithoutMutation() throws {
        try #require(Store.testing)
        let row = tabs(6)
        defer { row.forEach { $0.close() } }
        row[0].pin = "P"
        row[1].kept = true
        let moving = Nest(name: "Shell"), other = Nest(name: "Other")
        row[2].nest = moving
        row[3].nest = moving
        row[4].nest = other
        row[5].nest = other
        #expect(throws: Browser.GroupMiddle.self) {
            _ = try PhantomExtensionGroups.moveToday(moving, in: row, to: 2)
        }
        let moved = try #require(try PhantomExtensionGroups.moveToday(moving, in: row, to: -1))
        #expect(moved.elementsEqual([0, 1, 4, 5, 2, 3].map { row[$0] }, by: { $0 === $1 }))
        #expect(row[2].asleep && row[2].terminalSession == nil && row[2].nest === moving)
    }

    @Test func logicalMembershipNeverIncludesThePrivateRow() throws {
        try #require(Store.testing && Store.unitTests)
        let browser = Browser(windowID: UUID())
        let normal = tabs(1)[0], hidden = Tab(shy: true, later: .nonPersistent(), factory: .webKitOnly)
        hidden.nest = Nest(name: "Private folder")
        browser.lay([normal, hidden])
        defer { browser.letGo() }
        let model = ExtensionGroups(browser: browser, profile: normal.chromiumProfile)
        let result = try #require(try model.runLogical("tabGroups.membership", []) as? [String: Any])
        #expect(result["members"] as? [Int] == [-1])
        #expect((result["groups"] as? [[String: Any]])?.isEmpty == true)
        #expect(hidden.builtPage == nil && normal.builtPage == nil)
    }
}
#endif
