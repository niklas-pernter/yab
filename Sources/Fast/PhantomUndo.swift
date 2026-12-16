#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// The undo stack continues to retain its native closures, tabs and nests.
/// Only the IDs, section flags and deadlines used for planning cross the ABI.
@MainActor
enum PhantomUndo {
    static func sameTabs(_ a: RowShape, _ b: RowShape) -> Bool {
        let before = a.marks.map { PhantomID(bytes: $0.tab.id.uuid) }
        let after = b.marks.map { PhantomID(bytes: $0.tab.id.uuid) }
        return phantom_undo_same_tabs(before, before.count, after, after.count)
    }

    static func restore(_ shape: RowShape, live: [Tab], replacing: [UUID: Tab]) -> (row: [Tab], pairs: [Pair]) {
        var tabs = live
        var originals: [PhantomID] = []
        for (id, replacement) in replacing {
            originals.append(PhantomID(bytes: id.uuid))
            tabs.append(replacement)
        }
        let sources = tabs.map {
            PhantomUndoTab(id: PhantomID(bytes: $0.id.uuid), pin: $0.pin != nil, kept: $0.kept, source: 0)
        }
        var marks = shape.marks.map {
            PhantomUndoTab(id: PhantomID(bytes: $0.tab.id.uuid), pin: $0.pin != nil, kept: $0.kept, source: 0)
        }
        var links = shape.pairs.map {
            PhantomUndoPair(pair: PhantomPair(first: PhantomID(bytes: $0.first.uuid), second: PhantomID(bytes: $0.second.uuid)),
                            keep: false)
        }
        var order = [Int](repeating: 0, count: tabs.count)
        let used = phantom_undo_row(sources, sources.count, originals, originals.count, &marks, shape.marks.count,
                                    &links, shape.pairs.count, &order)
        // Restore in snapshot order before publishing the rebuilt row.
        for i in marks.indices where marks[i].source < tabs.count {
            shape.marks[i].apply(to: tabs[marks[i].source])
        }
        let pairs = links.indices.compactMap { i -> Pair? in
            guard links[i].keep else { return nil }
            let pair = links[i].pair
            return Pair(first: UUID(uuid: pair.first.bytes), second: UUID(uuid: pair.second.bytes), share: shape.pairs[i].share)
        }
        return (order.prefix(used).map { tabs[$0] }, pairs)
    }

    static func pick(_ steps: [UndoStep], ghosts: [Browser.Ghost], checking: Bool = false) -> PhantomUndoChoice {
        var members: [PhantomID] = []
        let entries = steps.map { step -> PhantomUndoStep in
            switch step {
            case .closed(let ids):
                if !ghosts.isEmpty { members.append(contentsOf: ids.lazy.map { PhantomID(bytes: $0.uuid) }) }
                return PhantomUndoStep(end: members.count, deadline: 0, closed: true, expires: false)
            case .done(_, let until, _):
                return PhantomUndoStep(end: members.count, deadline: until?.timeIntervalSinceReferenceDate ?? 0,
                                       closed: false, expires: until != nil)
            }
        }
        let available = ghosts.map { PhantomID(bytes: $0.id.uuid) }
        return phantom_undo_pick(entries, entries.count, members, members.count, available, available.count,
                                 Date().timeIntervalSinceReferenceDate, checking)
    }
}
#endif
