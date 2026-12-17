#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// The native planner handles only identity and position. Keep Swift's
/// canonical Unicode string equality when assigning keys for a single call.
enum PhantomSessionRows {
    struct Restored {
        let url: URL
        var id: UUID
        let key: UUID?
    }

    @MainActor static func returning(_ entries: [Session.Entry], keyed: Int, mail: Bool) -> [Restored?] {
        PhantomRestore(entries, keyed: keyed, mail: mail).returning
    }

    /// Use one snapshot of live IDs. An invalid or suppressed row cannot
    /// claim an ID, and a shared entry gets a window-local ID as usual.
    @MainActor static func identify(_ entries: [Session.Entry], urls: [URL?], plan: [PhantomRestoreTab]) -> [Restored?] {
        guard !entries.isEmpty else { return [] }
        var ids = Tab.every.compactMap { $0.gone ? nil : $0.id }
        let live = ids.count
        var rows = [Restored?]()
        rows.reserveCapacity(entries.count)
        for (i, entry) in entries.enumerated() {
            guard plan[i].include, let url = urls[i] else {
                rows.append(nil)
                continue
            }
            let saved = entry.id.flatMap(UUID.init(uuidString:))
            let id = plan[i].keyed ? UUID() : (saved ?? UUID())
            ids.append(id)
            rows.append(Restored(url: url, id: id, key: plan[i].keyed ? saved ?? UUID() : saved))
        }
        let first = PhantomWorkspace.positions(ids, of: Array(ids.dropFirst(live)))
        var candidate = 0
        for i in rows.indices where rows[i] != nil {
            if first[candidate] != live + candidate { rows[i]?.id = UUID() }
            candidate += 1
        }
        return rows
    }

    enum Mode: UInt8 { case join, replace, recover, fold, unpin, unfold, pinPairs }
    struct Result {
        var shape: Session.Shape
        var keyed: Int
        var strays: Int
        var pins: [Session.Entry]
    }

    static func plan(_ mode: Mode, _ own: Session.Shape, list: [Session.Entry] = [], today: Bool = false,
                     pinPairs: [Session.Pair]? = nil) -> Result {
        var keys: [String: Int] = [:]
        let usesID = mode == .join || mode == .replace || mode == .recover
        let count = list.count + own.tabs.count
        if usesID { keys.reserveCapacity(count) }
        func key(_ text: String?) -> Int {
            guard let text else { return 0 }
            if let id = keys[text] { return id }
            let id = keys.count + 1
            keys[text] = id
            return id
        }
        func item(_ tab: Session.Entry) -> PhantomSessionItem {
            let place = mode == .join ? key(tab.home ?? tab.url) : 0
            return PhantomSessionItem(key: usesID ? key(tab.id) : 0, place: place, pinned: tab.pin != nil,
                                      kept: tab.kept == true, shared: tab.shared == true,
                                      local_terminal: tab.url == TerminalPage.url.absoluteString)
        }
        var items = [PhantomSessionItem]()
        items.reserveCapacity(count)
        for entry in list { items.append(item(entry)) }
        for entry in own.tabs { items.append(item(entry)) }
        let pairs = ((pinPairs ?? []) + (own.pairs ?? [])).map {
            PhantomSavedPair(first: $0.first, second: $0.second, share: $0.share)
        }
        var choices = [PhantomChoice](repeating: PhantomChoice(), count: count)
        var links = [PhantomSavedPair](repeating: PhantomSavedPair(), count: pairs.count)
        let joined = phantom_reconcile(mode.rawValue, today, items, items.count, list.count, pairs, pairs.count,
                                       pinPairs?.count ?? 0, own.active, own.front != nil, &choices, &links)
        let split = links.prefix(joined.npairs).map { Session.Pair(first: $0.first, second: $0.second, share: $0.share) }
        let first = mode == .unfold ? joined.keyed : 0
        var row: [Session.Entry] = []
        if mode != .pinPairs {
            row.reserveCapacity(joined.count - first)
            for choice in choices[first..<joined.count] {
                var entry = choice.record < list.count ? list[choice.record] : own.tabs[choice.record - list.count]
                // A shared tab can have a different page in each window.
                if choice.page >= 0 {
                    let local = own.tabs[choice.page]
                    entry.url = local.url
                    entry.title = local.title
                    entry.seen = local.seen
                    entry.visits = local.visits
                    entry.depth = local.depth
                }
                row.append(entry)
            }
        }
        let pins = choices.prefix(first).map { own.tabs[$0.record] }
        let shape = Session.Shape(tabs: row, front: joined.selected ? joined.active : nil, pairs: split.isEmpty ? nil : split)
        return Result(shape: shape, keyed: joined.keyed, strays: joined.strays, pins: pins)
    }
}
#endif
