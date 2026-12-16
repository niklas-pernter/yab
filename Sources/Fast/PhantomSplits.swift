#if PHANTOM_RUST
import Foundation
import PhantomTabs

@MainActor
enum PhantomSplits {
    /// Original slots refer to this snapshot only. Copies carried from a
    /// pinned or filed page do not yet have slots in the current window.
    static func arrange(in browser: Browser, anchor: Tab, moving: Tab, leading: Bool,
                        displacing old: Tab? = nil, swapping: Bool = false) -> (row: [Tab], inheritMoving: Bool)? {
        let tabs = browser.tabs
        guard anchor.id != moving.id else { return nil }
        let core = browser.browserCore
        let a = core.find(anchor.id, in: tabs) ?? tabs.count
        let b = core.find(moving.id, in: tabs) ?? tabs.count
        let displaced = old.flatMap { core.find($0.id, in: tabs) } ?? tabs.count
        let request = PhantomSplitEdit(anchor: a, moving: b, displaced: displaced,
                                       kept: a == tabs.count ? browser.keptEnd : 0,
                                       operation: swapping ? 2 : old == nil ? 0 : 1, leading: leading,
                                       anchor_filed: anchor.kept || anchor.nest != nil,
                                       moving_filed: moving.kept || moving.nest != nil)
        var order = [Int](repeating: 0, count: tabs.count + 2)
        let plan = phantom_split_edit(tabs.count, request, &order)
        guard plan.count > 0 else { return nil }
        let row = order.prefix(plan.count).map { slot in
            if slot == tabs.count { return anchor }
            if slot == tabs.count + 1 { return moving }
            return tabs[slot]
        }
        return (row, plan.inherit_moving)
    }

    static func neighbor(in browser: Browser, active: Tab) -> Tab? {
        let tabs = browser.tabs
        guard browser.splitFits, let at = browser.browserCore.find(active.id, in: tabs) else { return nil }
        let book = browser.folderBook
        let row = tabs.map { tab in
            PhantomSplitCandidate(id: PhantomID(bytes: tab.id.uuid), touched: tab.touched.timeIntervalSinceReferenceDate,
                                  pin: tab.pin != nil, bench: tab.bench, agent: book.theirs(tab), blank: tab.isBlank)
        }
        let pairs = browser.pairs.map { PhantomPair(first: PhantomID(bytes: $0.first.uuid), second: PhantomID(bytes: $0.second.uuid)) }
        let slot = phantom_split_neighbor(row, row.count, at, pairs, pairs.count)
        return tabs.indices.contains(slot) ? tabs[slot] : nil
    }
}
#endif
