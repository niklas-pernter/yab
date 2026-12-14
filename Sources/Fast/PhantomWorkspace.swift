#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// Use value snapshots at the Swift/Rust boundary. Each result applies
/// only to the exact input order used during this call.
enum PhantomWorkspace {
    static func landing(_ ids: [UUID], parents: [UUID?], from: Int, top: Int, paired: Bool) -> Int {
        let row = ids.indices.map { i in
            let parent = parents.indices.contains(i) ? parents[i] : nil
            return PhantomLink(id: PhantomID(bytes: ids[i].uuid),
                               parent: PhantomID(bytes: (parent ?? ids[i]).uuid), linked: parent != nil)
        }
        return phantom_landing(row, row.count, from, top, paired)
    }

    static func positions(_ ids: [UUID], of keys: [UUID]) -> [Int] {
        let row = ids.map { PhantomID(bytes: $0.uuid) }
        let wanted = keys.map { PhantomID(bytes: $0.uuid) }
        var slots = [Int](repeating: -1, count: keys.count)
        phantom_positions(row, row.count, wanted, wanted.count, &slots)
        return slots
    }

    @MainActor static func unique(_ offered: [Tab]) -> [Tab] {
        let row = offered.map { PhantomID(bytes: $0.id.uuid) }
        var slots = [Int](repeating: -1, count: row.count)
        phantom_positions(row, row.count, row, row.count, &slots)
        return offered.indices.compactMap { slots[$0] == $0 ? offered[$0] : nil }
    }

    static func folder(kept: [Bool], limit: Int, open: Bool, sealed: Bool, carried: Bool,
                       folding: Bool) -> (members: [PhantomMember], hidden: Int) {
        var members = kept.map { PhantomMember(order: 0, more: 0, kept: $0, shown: false, listed: false) }
        let hidden = phantom_folder(&members, kept.count, limit, open, sealed, carried, folding)
        return (members, hidden)
    }

    static func save(_ pairs: [Pair], active: UUID?, written: [UUID]) -> (pairs: [Session.Pair], front: Int?) {
        // Most spaces have no splits, so only one position is needed.
        guard !pairs.isEmpty else { return ([], active.flatMap { written.firstIndex(of: $0) }) }
        var keys: [UUID] = []
        keys.reserveCapacity(2 * pairs.count + 1)
        for pair in pairs { keys.append(pair.first); keys.append(pair.second) }
        if let active { keys.append(active) }
        let slots = positions(written, of: keys)
        let kept = pairs.indices.compactMap { i -> Session.Pair? in
            let a = slots[2 * i], b = slots[2 * i + 1]
            guard a >= 0, b >= 0 else { return nil }
            return Session.Pair(first: a, second: b, share: Double(pairs[i].share))
        }
        return (kept, active == nil ? nil : slots.last.flatMap { $0 >= 0 ? $0 : nil })
    }

    static func restore(_ kept: [Session.Pair], made: [Int: UUID]) -> [Pair] {
        var rows = kept.indices.compactMap { i -> PhantomSplit? in
            let entry = kept[i]
            guard let a = made[entry.first], let b = made[entry.second] else { return nil }
            let pair = PhantomPair(first: PhantomID(bytes: a.uuid), second: PhantomID(bytes: b.uuid))
            return PhantomSplit(pair: pair, share: entry.share, slot: i)
        }
        let total = rows.count
        let n = phantom_restore(&rows, total, Double(Pair.least), Double(Pair.most))
        return rows.prefix(n).map {
            Pair(first: UUID(uuid: $0.pair.first.bytes), second: UUID(uuid: $0.pair.second.bytes),
                 share: CGFloat($0.share))
        }
    }

    /// Shared pins and agent tabs can match an ordinary row, but never
    /// become its representative. No private address is examined.
    @MainActor static func duplicates(_ tabs: [Tab], shared: [Tab]) -> [UUID: UUID] {
        let visible = tabs.filter { !$0.shy }
        let all = visible + shared.filter { !$0.shy }
        var bytes: [UInt8] = []
        var keys: [PhantomKey] = []
        var ids: [UUID] = []
        for (i, tab) in all.enumerated() {
            guard let key = NativeControl.sameAddress(tab) else { continue }
            let start = bytes.count
            bytes.append(contentsOf: key.precomposedStringWithCanonicalMapping.utf8)
            keys.append(PhantomKey(start: start, length: bytes.count - start, first: 0,
                                   eligible: i < visible.count && !tab.bench))
            ids.append(tab.id)
        }
        phantom_groups(bytes, bytes.count, &keys, ids.count)
        var result: [UUID: UUID] = [:]
        for (i, key) in keys.enumerated() where key.first < ids.count && ids[i] != ids[key.first] {
            result[ids[i]] = ids[key.first]
        }
        return result
    }
}
#endif
