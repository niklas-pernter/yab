#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// Only positions, IDs and folder membership cross this boundary. The
/// browser owns all tabs, snapshots and page history throughout a batch.
@MainActor
enum PhantomReopen {
    typealias Ghost = Browser.Ghost

    static func archive(_ group: [Tab], row: [Tab], visible: (Tab.ID) -> Bool)
        -> (remaining: [Tab], closing: ArraySlice<Int>)? {
        guard !group.isEmpty else { return nil }
        let requested = Set(group.map(ObjectIdentifier.init))
        let candidates = row.map { tab in
            let picked = !tab.gone && requested.contains(ObjectIdentifier(tab))
            return PhantomArchive(id: PhantomID(bytes: tab.id.uuid), picked: picked,
                                  visible: picked && visible(tab.id), retained: tab.pin != nil || tab.kept,
                                  terminal: picked && tab.holdsTerminal)
        }
        var order = [Int](repeating: 0, count: row.count)
        let left = phantom_put_away(candidates, candidates.count, &order)
        guard left < row.count else { return nil }
        return (order.prefix(left).map { row[$0] }, order[left...])
    }

    static func batch(_ id: UUID, in ghosts: [Ghost], live: Int, kept: Int)
        -> (group: [Ghost], order: ArraySlice<Int>)? {
        let input = ghosts.map {
            PhantomGhost(batch: PhantomID(bytes: ($0.batch ?? $0.id).uuid), index: $0.index, batched: $0.batch != nil)
        }
        var selected = [Int](repeating: 0, count: ghosts.count)
        var order = [Int](repeating: 0, count: live + ghosts.count)
        let used = phantom_reopen(input, input.count, PhantomID(bytes: id.uuid), live, kept, &selected, &order)
        guard used > 0 else { return nil }
        return (selected.prefix(used).map { ghosts[$0] }, order.prefix(live + used))
    }

    /// Reuse the same Nest objects, including two visiting copies of the
    /// same persisted folder that have different lifetimes in this window.
    static func folders(_ back: [(Tab, Ghost)], in row: [Tab]) -> (refresh: Bool, kept: [(Tab, Ghost)]) {
        var tokens: [ObjectIdentifier: Int] = [:]
        func token(_ nest: Nest?) -> Int {
            guard let nest else { return 0 }
            let key = ObjectIdentifier(nest)
            if let known = tokens[key] { return known }
            let next = tokens.count + 1
            tokens[key] = next
            return next
        }
        var entries = back.map { _, ghost in
            PhantomRefile(folder: token(ghost.nest), position: ghost.keptAt ?? .max,
                          alone: ghost.nest?.staysAlone ?? false, kept: ghost.kept, attach: false)
        }
        let existing: [Int] = tokens.isEmpty ? [] : row.compactMap { tab in
            tab.nest.flatMap { tokens[ObjectIdentifier($0)] }
        }
        var kept = [Int](repeating: 0, count: back.count)
        let n = phantom_refold(&entries, back.count, existing, existing.count, &kept)
        var refresh = false
        for i in entries.indices where entries[i].attach {
            back[i].0.nest = back[i].1.nest
            refresh = true
        }
        return (refresh, kept.prefix(n).map { back[$0] })
    }

    static func keptSpot(_ at: Int, in nest: Nest?, row: [Tab], excluding tab: Tab) -> Int {
        var depth: [ObjectIdentifier: Int] = [:]
        for (i, node) in (nest?.chain ?? []).enumerated() { depth[ObjectIdentifier(node)] = i + 1 }
        var overlap: [Int] = []
        for member in row where member.kept && member !== tab {
            let shared = member.nest?.chain.reversed().lazy.compactMap { depth[ObjectIdentifier($0)] }.first
            overlap.append(shared ?? 0)
        }
        return phantom_kept_spot(overlap, overlap.count, at)
    }
}
#endif
