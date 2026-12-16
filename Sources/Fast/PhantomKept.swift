#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// A plan is consumed synchronously on the main actor. Its slots refer to
/// the original row followed by the incoming list, never to Swift pointers.
@MainActor
struct PhantomKept {
    private enum Action: UInt8 {
        case keep, discard, demote, close, detach
    }

    private let tabs: [PhantomKeptTab]
    private let entries: [PhantomKeptEntry]
    private let order: ArraySlice<Int>
    let pairs: [Pair]
    let clearFront: Bool

    private static func record(_ tab: Tab, front: UUID?, listed: Bool) -> PhantomKeptTab {
        PhantomKeptTab(id: PhantomID(bytes: tab.id.uuid), key: PhantomID(bytes: KeptEverywhere.key(tab).uuid),
                       listed: listed, shared: tab.everywhere != nil, pinned: tab.pin != nil, kept: tab.kept,
                       asleep: tab.asleep, front: tab.id == front, mirrored: tab.keptKey != nil, action: 0)
    }

    private static func split(_ pair: Pair) -> PhantomPair {
        PhantomPair(first: PhantomID(bytes: pair.first.uuid), second: PhantomID(bytes: pair.second.uuid))
    }

    init?(in browser: Browser, row: [Tab], list: [Session.Entry], marks: KeptEverywhere.Marks?,
          front: UUID?, pairs: [Pair]) {
        // A tab without a writable address stays local even if kept. Build
        // the metadata and the eligibility snapshot in the same pass.
        var local: [Session.Entry] = []
        local.reserveCapacity(min(row.count, list.count))
        var tabs = row.map { tab in
            let item = browser.listed(tab) ? browser.sessionEntry(tab, id: KeptEverywhere.key(tab)) : nil
            if let item { local.append(item) }
            return Self.record(tab, front: front, listed: item != nil)
        }
        if local.count == list.count, KeptEverywhere.marks(local) == (marks ?? KeptEverywhere.marks(list)) {
            return nil
        }

        // Older lists may have noncanonical identifiers. As with the
        // original string lookup, only an exact UUID string can match.
        var entries = list.map { item in
            let key = item.id.flatMap(UUID.init(uuidString:))
            return PhantomKeptEntry(key: key.map { PhantomID(bytes: $0.uuid) } ?? PhantomID(),
                                    identified: item.id != nil, canonical: key != nil && key?.uuidString == item.id,
                                    pinned: item.pin != nil, kept: item.kept == true, reuse: -1, restore: false)
        }
        let links = pairs.map(Self.split)
        var kept = [Bool](repeating: false, count: pairs.count)
        var slots = [Int](repeating: 0, count: row.count + list.count)
        let result = phantom_follow_kept(&tabs, row.count, &entries, list.count, links, links.count,
                                         KeptEverywhere.today, &slots, &kept)
        self.tabs = tabs
        self.entries = entries
        order = slots.prefix(result.count)
        self.pairs = pairs.indices.compactMap { kept[$0] ? pairs[$0] : nil }
        clearFront = result.clear_front
    }

    /// Apply metadata in source order so shared folders use the same
    /// object and name even when pins move ahead of a local kept tab.
    func apply(in browser: Browser, space: UUID, row: [Tab], list: [Session.Entry], nests: inout [String: Nest])
        -> (row: [Tab], closing: [Tab], shutting: [Tab]) {
        var incoming = [Tab?](repeating: nil, count: entries.count)
        for i in entries.indices where entries[i].identified {
            let plan = entries[i], entry = list[i]
            guard let tab = plan.reuse >= 0 ? row[plan.reuse] : browser.keptCopy(entry, space: space) else { continue }
            if plan.restore, let url = URL(string: entry.url), (tab.pending ?? tab.address) != url {
                tab.restore(url: url, title: entry.title)
            }
            browser.takeKept(entry, into: tab, nests: &nests)
            incoming[i] = tab
        }
        var closing: [Tab] = [], shutting: [Tab] = []
        for i in tabs.indices {
            let tab = row[i]
            switch Action(rawValue: tabs[i].action) {
            case .discard:
                closing.append(tab)
            case .demote, .close:
                tab.pin = nil
                tab.kept = false
                tab.live = nil
                if tabs[i].action == Action.close.rawValue {
                    shutting.append(tab)
                } else {
                    tab.nest = nil
                    tab.keptKey = nil
                }
            default: break
            }
        }
        let next = order.compactMap { $0 < row.count ? row[$0] : incoming[$0 - row.count] }
        return (next, closing, shutting)
    }

    static func ownToday(_ row: [Tab], front: UUID?, pairs: [Pair]) -> (left: [Tab], going: [Tab]) {
        var records = row.map { tab in
            var entry = record(tab, front: front, listed: false)
            // A tab that has since opened a shell cannot be recreated
            // from its old shared key, even when its page is asleep.
            if entry.mirrored && entry.asleep && tab.holdsTerminal { entry.asleep = false }
            return entry
        }
        let links = pairs.map(split)
        var slots = [Int](repeating: 0, count: row.count)
        let count = phantom_keep_own_today(&records, row.count, links, links.count, &slots)
        var going: [Tab] = []
        for i in records.indices {
            switch Action(rawValue: records[i].action) {
            case .discard: going.append(row[i])
            case .detach: row[i].keptKey = nil
            default: break
            }
        }
        return (slots.prefix(count).map { row[$0] }, going)
    }
}
#endif
