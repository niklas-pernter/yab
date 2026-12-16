#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// Rust plans from value snapshots only. The Swift session queue owns all
/// I/O, including deciding whether a candidate file is readable and healthy.
enum PhantomRecovery {
    enum Inventory: UInt8 { case recovery, inferSpaces, windowRows }

    static func filename(space: UUID?, window: UUID?) -> String {
        let home = PhantomID(bytes: Space.firstID.uuid)
        // session-window-<UUID>-<UUID>.json is the longest valid basename.
        return String(unsafeUninitializedCapacity: 93) { buffer in
            let count = phantom_session_name(PhantomID(bytes: (space ?? Space.firstID).uuid), home,
                                             window.map { PhantomID(bytes: $0.uuid) } ?? PhantomID(),
                                             window != nil, buffer.baseAddress, buffer.count)
            precondition(count > 0)
            return count
        }
    }

    static func files(_ names: [String], for mode: Inventory, target: UUID? = nil) -> [(slot: Int, id: UUID)] {
        var namesUTF8: [UInt8] = []
        var ends: [Int] = []
        ends.reserveCapacity(names.count)
        for name in names {
            namesUTF8.append(contentsOf: name.utf8)
            ends.append(namesUTF8.count)
        }
        var out = [PhantomSessionFile](repeating: PhantomSessionFile(), count: names.count)
        let n = phantom_session_files(namesUTF8, namesUTF8.count, ends, ends.count, mode.rawValue,
                                      PhantomID(bytes: Space.firstID.uuid),
                                      PhantomID(bytes: (target ?? Space.firstID).uuid), &out)
        return out.prefix(n).map { ($0.slot, UUID(uuid: $0.id.bytes)) }
    }

    static func slots(_ spaces: [Space], excluding: Set<UUID> = []) -> ArraySlice<Int> {
        let ids = spaces.map { PhantomID(bytes: $0.id.uuid) }
        let ignored = excluding.map { PhantomID(bytes: $0.uuid) }
        var slots = [Int](repeating: 0, count: spaces.count)
        let n = phantom_space_slots(ids, ids.count, ignored, ignored.count, &slots)
        return slots.prefix(n)
    }

    static func link(_ spaces: inout [Space]) -> [(from: UUID, to: UUID)] {
        guard spaces.contains(where: { $0.ownSignIns && $0.signedInAs != nil && $0.signInWith == nil }) else { return [] }
        // Keep Foundation's exact profile-name comparison, including
        // canonical Unicode equivalence. Unnamed stores stay separate.
        var names: [String: Int] = [:]
        var profiles = spaces.map { space in
            var key = 0
            if let name = space.signedInAs, space.ownSignIns {
                key = names[name] ?? (names.count + 1)
                names[name] = key
            }
            return PhantomProfileOwner(id: PhantomID(bytes: space.id.uuid),
                                       owner: PhantomID(bytes: (space.signInWith ?? space.id).uuid),
                                       profile: key, own: space.ownSignIns, linked: space.signInWith != nil, joined: false)
        }
        phantom_profile_owners(&profiles, spaces.count)
        var joined: [(UUID, UUID)] = []
        for i in profiles.indices where profiles[i].joined {
            let owner = UUID(uuid: profiles[i].owner.bytes)
            spaces[i].signInWith = owner
            joined.append((spaces[i].id, owner))
        }
        return joined
    }
}
#endif
