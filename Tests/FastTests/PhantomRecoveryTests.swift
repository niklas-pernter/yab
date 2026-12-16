#if PHANTOM_RUST
import Foundation
import Testing
@testable import Fast

struct PhantomRecoveryTests {
    @Test func existingBasenamesAndQuarantinedRowsStayDistinct() {
        let space = UUID(), window = UUID()
        let first = "session-window-\(window.uuidString)"
        let row = "session-\(space.uuidString).json"
        let target = "\(first)-\(space.uuidString).json"
        #expect(PhantomRecovery.filename(space: nil, window: nil) == "session.json")
        #expect(PhantomRecovery.filename(space: Space.firstID, window: window) == "\(first).json")
        #expect(PhantomRecovery.filename(space: space, window: nil) == row)
        #expect(PhantomRecovery.filename(space: space, window: window) == target)
        let names = ["session.json", "\(first).json", row, target, "session-window-old-\(space.uuidString).json",
                     "\(first).unreadable-123-\(space.uuidString).json", "session-\(UUID()).json.bak",
                     "\(first)-\(UUID()).json", "🍎", "session-\(space.uuidString.lowercased()).json"]
        let main = PhantomRecovery.files(names, for: .recovery)
        #expect(main.map(\.slot) == [2, 9, 0])
        #expect(main.map(\.id) == [space, space, Space.firstID])
        #expect(PhantomRecovery.files(names, for: .inferSpaces).map(\.slot) == [2, 9])
        #expect(PhantomRecovery.files(names, for: .windowRows, target: space).map(\.slot) == [3])
        #expect(PhantomRecovery.files(names, for: .windowRows, target: Space.firstID).isEmpty)
    }

    @Test func duplicateIdentitiesDoNotReplaceExistingOwnership() {
        let main = Space(id: UUID(), name: "Personal", icon: "folder", ownSignIns: true)
        var second = main
        second.ownSignIns = false
        let deleted = Space(id: UUID(), name: "Old", icon: "folder", ownSignIns: false)
        let later = Space(id: UUID(), name: "Work", icon: "folder", ownSignIns: true)
        let slots = PhantomRecovery.slots([main, deleted, second, later], excluding: [deleted.id])
        #expect(Array(slots) == [0, 3])
    }

    @Test func profileLinksUseSwiftNameEqualityAndExplicitOwners() {
        let owner = UUID()
        var spaces = ["Café", "Cafe\u{301}", "CAFÉ", "Café"].map { name in
            Space(id: UUID(), name: name, icon: "folder", ownSignIns: true, signedInAs: name)
        }
        spaces[1].signInWith = owner
        spaces[3].ownSignIns = false
        let changes = PhantomRecovery.link(&spaces)
        #expect(changes.count == 1)
        #expect(changes.first?.from == spaces[0].id && changes.first?.to == owner)
        #expect(spaces[2].signInWith == nil && spaces[3].signInWith == nil)
        #expect(PhantomRecovery.link(&spaces).isEmpty)
    }
}
#endif
