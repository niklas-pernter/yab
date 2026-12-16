#if PHANTOM_RUST
import Foundation
import PhantomTabs

enum PhantomPins {
    enum Mode: UInt8 { case merge, share, follow }
    enum Pairs: UInt8 { case join, follow, partition }

    private struct Pool {
        var records: [PhantomPin] = []
        var bytes: [UInt8] = []

        mutating func append(key: UUID? = nil, address: String? = nil, asleep: Bool = false, front: Bool = false) {
            let start = bytes.count
            // Swift compares strings by canonical equivalence. URL strings
            // are normally ASCII, but imported labels can contain Unicode.
            if let address {
                if address.utf8.allSatisfy({ $0 < 128 }) {
                    bytes.append(contentsOf: address.utf8)
                } else {
                    bytes.append(contentsOf: address.precomposedStringWithCanonicalMapping.utf8)
                }
            }
            records.append(PhantomPin(key: key.map { PhantomID(bytes: $0.uuid) } ?? PhantomID(),
                                      start: start, length: bytes.count - start, has_address: address != nil,
                                      has_key: key != nil, asleep: asleep, front: front,
                                      dropped: false, restore: false, reuse: -1))
        }

        mutating func match(_ mode: Mode, local: Int, addresses: Bool = false) {
            let count = records.count
            let valid = phantom_pin_match(&records, count, local, bytes, bytes.count, mode.rawValue, addresses)
            precondition(valid)
        }
    }

    static func merge<T>(_ rows: [[T]], address: (T) -> String?) -> (kept: [T], dropped: [T]) {
        let all = rows.joined()
        var pool = Pool()
        for item in all { pool.append(address: address(item)) }
        pool.match(.merge, local: pool.records.count)
        var kept = [T](), dropped = [T]()
        kept.reserveCapacity(pool.records.count)
        for (item, record) in zip(all, pool.records) {
            if record.dropped { dropped.append(item) } else { kept.append(item) }
        }
        return (kept, dropped)
    }

    static func ordered<T>(_ items: [T], id: (T) -> UUID, by order: [UUID]) -> [T] {
        guard items.count > 1, !order.isEmpty else { return items }
        let ids = items.map { PhantomID(bytes: id($0).uuid) }
        let keys = order.map { PhantomID(bytes: $0.uuid) }
        var slots = [Int](repeating: 0, count: items.count)
        phantom_pin_order(ids, ids.count, keys, keys.count, &slots)
        return slots.map { items[$0] }
    }

    struct Change {
        let entry: Session.Entry
        let key: UUID
        let reuse: Tab?
        let restore: Bool
    }

    @MainActor static func plan(_ mode: Mode, mine: [Tab], incoming: [Session.Entry],
                                front: UUID? = nil, addresses: Bool = false) -> (changes: [Change], dropped: [Tab]) {
        var pool = Pool()
        pool.records.reserveCapacity(mine.count + incoming.count)
        for tab in mine {
            if mode == .share {
                pool.append(key: tab.id, address: Browser.pinAddress(tab))
            } else {
                pool.append(key: tab.everywhere, asleep: tab.asleep, front: tab.id == front)
            }
        }
        var keys: [UUID?] = []
        keys.reserveCapacity(incoming.count)
        for entry in incoming {
            let key = entry.id.flatMap(UUID.init(uuidString:)) ?? (mode == .share ? UUID() : nil)
            keys.append(key)
            pool.append(key: key, address: mode == .share ? entry.url : nil)
        }
        pool.match(mode, local: mine.count, addresses: addresses)
        let changes = incoming.indices.compactMap { i -> Change? in
            guard let key = keys[i] else { return nil }
            let result = pool.records[mine.count + i]
            return Change(entry: incoming[i], key: key, reuse: result.reuse < 0 ? nil : mine[result.reuse],
                          restore: result.restore)
        }
        return (changes, mine.indices.compactMap { pool.records[$0].dropped ? mine[$0] : nil })
    }

    @MainActor static func pairs(_ mode: Pairs, tabs: [Tab], local: [Pair] = [], incoming: [Pair])
        -> (kept: [Pair], parked: [Pair]) {
        if mode == .join && incoming.isEmpty { return (local, []) }
        if mode == .follow && local.isEmpty { return ([], []) }
        let all = local + incoming
        guard !all.isEmpty else { return ([], []) }
        let ids = tabs.map { PhantomID(bytes: $0.id.uuid) }
        let links = all.map { PhantomPair(first: PhantomID(bytes: $0.first.uuid), second: PhantomID(bytes: $0.second.uuid)) }
        var keep = [Bool](repeating: false, count: all.count)
        phantom_pin_pairs(ids, ids.count, links, links.count, local.count, mode.rawValue, &keep)
        var here = [Pair](), parked = [Pair]()
        // Follow applies the incoming pairs after its page closures.
        for i in (mode == .follow ? local.indices : all.indices) {
            if keep[i] { here.append(all[i]) } else if mode == .partition { parked.append(all[i]) }
        }
        return (here, parked)
    }
}
#endif
