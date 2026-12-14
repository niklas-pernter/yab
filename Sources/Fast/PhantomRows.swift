#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// Invalidated on any change to pairs, including a row restored from disk.
struct PhantomPairLocations {
    private var slots: [PhantomLocation] = []

    mutating func find(_ id: UUID, in pairs: [Pair]) -> Pair? {
        guard pairs.count >= 8 else { return pairs.first { $0.contains(id) } }
        if slots.isEmpty {
            slots.reserveCapacity(pairs.count * 2)
            for (slot, pair) in pairs.enumerated() {
                slots.append(PhantomLocation(id: PhantomID(bytes: pair.first.uuid), slot: slot))
                slots.append(PhantomLocation(id: PhantomID(bytes: pair.second.uuid), slot: slot))
            }
            let count = slots.count
            phantom_index(&slots, count)
        }
        var key = PhantomID(bytes: id.uuid)
        let slot = phantom_lookup(slots, slots.count, &key)
        return pairs.indices.contains(slot) && pairs[slot].contains(id) ? pairs[slot] : nil
    }
}

@MainActor
enum PhantomRows {
    static func repair(_ tabs: [Tab], _ pairs: [Pair]) -> (row: [Tab]?, kept: [Pair]) {
        let ids = tabs.map { PhantomID(bytes: $0.id.uuid) }
        let links = pairs.map { PhantomPair(first: PhantomID(bytes: $0.first.uuid), second: PhantomID(bytes: $0.second.uuid)) }
        var kept = [PhantomRepair](repeating: PhantomRepair(), count: links.count)
        var order = [Int](repeating: 0, count: tabs.count)
        let result = phantom_repair(ids, ids.count, links, links.count, &kept, &order)
        guard result.valid else { return Browser.swiftRepair(tabs, pairs) }
        return (result.changed ? order.map { tabs[$0] } : nil, kept.prefix(result.kept).map { entry in
            let pair = pairs[entry.slot]
            return entry.reversed ? Pair(first: pair.second, second: pair.first, share: 1 - pair.share) : pair
        })
    }

    static func move(_ tabs: [Tab], _ id: UUID, to index: Int, with other: UUID?) -> [Tab] {
        let ids = tabs.map { PhantomID(bytes: $0.id.uuid) }
        let drag = PhantomPair(first: PhantomID(bytes: id.uuid), second: PhantomID(bytes: (other ?? id).uuid))
        var order = [Int](repeating: 0, count: tabs.count)
        guard phantom_move(ids, ids.count, drag, max(0, index), &order) else { return tabs }
        return order.map { tabs[$0] }
    }

    static func arrange(_ tabs: [Tab], loose: [UUID]) -> [Tab]? {
        let row = tabs.map { PhantomRowTab(id: PhantomID(bytes: $0.id.uuid), pin: $0.pin != nil) }
        let requested = loose.map { PhantomID(bytes: $0.uuid) }
        var order = [Int](repeating: 0, count: tabs.count)
        guard phantom_arrange(row, row.count, requested, requested.count, &order) else { return nil }
        return order.map { tabs[$0] }
    }

    static func closing(_ tabs: [Tab], selected: Set<UUID>, landing: Bool, mail: Bool) -> (target: Int?, actions: [PhantomCloseTab]) {
        let ids = selected.map { PhantomID(bytes: $0.uuid) }
        let agents = Agents.shared
        var row = tabs.map { tab in
            PhantomCloseTab(id: PhantomID(bytes: tab.id.uuid), retained: tab.kept || tab.pin != nil,
                            sealed: (landing || selected.contains(tab.id)) && agents.sealed(tab),
                            agent: landing && Switcher.agents(tab), close: false, rest: false)
        }
        let target = phantom_close(&row, tabs.count, ids, ids.count, mail)
        return (landing && tabs.indices.contains(target) ? target : nil, row)
    }
}
#endif
