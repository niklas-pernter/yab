#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// One listener owns one Rust membership index. Titles, colors and native
/// folders stay in Swift. Build WebKit dictionaries only for delivery.
@MainActor
final class PhantomExtensionGroups {
    struct Info: Equatable {
        let id: Int
        let title: String
        let color: String
        let collapsed: Bool
        var payload: [String: Any] {
            ["id": id, "title": title, "color": color, "collapsed": collapsed, "shared": false]
        }
    }

    struct Snapshot {
        let entries: [PhantomGroupMember]
        let visible: Int
        let nests: [Int: Nest]
        let groups: [Int: Info]

        @MainActor init(_ row: [Tab], current: [Tab]? = nil, id: (UUID) -> Int, describe: (Int, Nest) -> Info) {
            // A hidden or unopened tab takes no slot in the extension's
            // row. Counting it would promote a parked group to the front.
            if let current {
                var count = 0
                for tab in current {
                    if count == row.count { break }
                    if row[count] === tab { count += 1 }
                }
                visible = count
            } else {
                visible = row.count
            }
            var folders: [Int: Nest] = [:]
            entries = row.map { tab in
                let nest = tab.nest
                let group = nest.map { id($0.id) } ?? -1
                if let nest { folders[group] = nest }
                return PhantomGroupMember(tab: PhantomID(bytes: tab.id.uuid), group: group)
            }
            nests = folders
            var info: [Int: Info] = [:]
            for (id, nest) in folders { info[id] = describe(id, nest) }
            groups = info
        }

        var payload: [String: Any] {
            ["members": entries.map(\.group), "groups": groups.values.map(\.payload)]
        }
    }

    private let handle = phantom_ext_groups_new()!
    private var last: [Int: Info] = [:]

    deinit { phantom_ext_groups_free(handle) }

    /// Borrowed event buffers never cross a WebKit callback, which can
    /// synchronously change tabs again. The first pass seeds the observer.
    func update(_ snapshot: Snapshot, called: Int? = nil, seed: Bool = false) -> [String: Any]? {
        let updated = snapshot.groups.compactMap { id, info in last[id] != info ? id : nil }
        let row = snapshot.entries
        let delta = phantom_ext_groups_diff(handle, row, row.count, snapshot.visible, updated, updated.count, called ?? -1)
        guard delta.notify else { return nil }
        defer { last = snapshot.groups }
        guard !seed else { return nil }
        let names = ["onCreated", "onUpdated", "onRemoved", "onMoved"]
        let events: [[Any]] = UnsafeBufferPointer(start: delta.events, count: delta.count).compactMap { event in
            let groups = event.kind == 2 ? last : snapshot.groups
            guard let group = groups[event.group] else { return nil }
            return [names[Int(event.kind)], group.payload]
        }
        let changed = UnsafeBufferPointer(start: delta.changes, count: delta.changed).map { [$0.slot, $0.group] }
        return ["e": events, "t": changed, "s": snapshot.payload]
    }

    nonisolated static func order(_ members: [Int]) -> [Int] {
        var result = [Int](repeating: 0, count: members.count)
        let n = phantom_ext_group_order(members, members.count, &result)
        result.removeLast(result.count - n)
        return result
    }

    nonisolated static func moved(from old: [Int], to new: [Int]) -> [Int] {
        var result = [Int](repeating: 0, count: new.count)
        let n = phantom_ext_group_moves(old, old.count, new, new.count, &result)
        result.removeLast(result.count - n)
        return result
    }

    nonisolated static func regrouped(from before: [UUID: Int], to row: [(UUID, Int)]) -> [[Int]] {
        let old = before.map { PhantomGroupMember(tab: PhantomID(bytes: $0.key.uuid), group: $0.value) }
        let new = row.map { PhantomGroupMember(tab: PhantomID(bytes: $0.0.uuid), group: $0.1) }
        var changes = [PhantomGroupChange](repeating: PhantomGroupChange(), count: row.count)
        let n = phantom_ext_regrouped(old, old.count, new, new.count, &changes)
        return changes.prefix(n).map { [$0.slot, $0.group] }
    }

    nonisolated private static func slot(_ id: UUID?, pin: Bool, kept: Bool, member: Bool) -> PhantomGroupSlot {
        PhantomGroupSlot(folder: id.map { PhantomID(bytes: $0.uuid) } ?? PhantomID(), filed: id != nil,
                         pin: pin, kept: kept, member: member)
    }

    nonisolated static func todayPlace(_ index: Int, in rest: [(folder: UUID?, kept: Bool)]) throws -> Int {
        let slots = rest.map { slot($0.folder, pin: false, kept: $0.kept, member: false) }
        let at = phantom_ext_group_place(slots, slots.count, index, 0, nil)
        guard at >= 0 else { throw Browser.GroupMiddle() }
        return at
    }

    static func moveToday(_ nest: Nest, in row: [Tab], to index: Int) throws -> [Tab]? {
        let slots = row.map { slot($0.nest?.id, pin: $0.pin != nil, kept: $0.kept, member: $0.nest === nest) }
        var order = [Int](repeating: 0, count: row.count)
        let at = phantom_ext_group_place(slots, slots.count, index, 1, &order)
        if at == -2 { return nil }
        guard at >= 0 else { throw Browser.GroupMiddle() }
        return order.map { row[$0] }
    }

    static func keptPlace(_ nest: Nest, in row: [Tab], to index: Int) -> Int {
        let slots = row.map { tab in
            slot(nil, pin: tab.pin != nil, kept: tab.kept, member: tab.kept && tab.nest?.within(nest) == true)
        }
        return phantom_ext_group_place(slots, slots.count, index, 2, nil)
    }
}
#endif
