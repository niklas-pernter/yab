#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// A filing plan borrows the current row only. Applying its permutation
/// retains each live object, including both sides of a terminal split.
@MainActor
enum PhantomFiling {
    enum Kind: UInt8 {
        case keep, release, newToday, fileToday, landKept, landToday, moveKept, moveToday, unfileKept, unfileToday
    }

    struct Plan {
        let row: [Tab]
        let members: ArraySlice<Tab>
    }

    static func anchor(_ group: [Tab], around: Tab?, row: [Tab]) -> (first: Tab?, before: Int?) {
        let picked = Set(group.map(ObjectIdentifier.init))
        let input = row.map { tab in
            var item = PhantomFilingTab()
            item.pick = picked.contains(ObjectIdentifier(tab)) ? 1 : 0
            item.kept = tab.kept
            return item
        }
        let at = around.flatMap { target in row.firstIndex { $0 === target } } ?? -1
        let result = phantom_filing_anchor(input, input.count, at)
        let first = around ?? (row.indices.contains(result.first) ? row[result.first] : nil)
        return (first, result.before < 0 ? nil : result.before)
    }

    static func plan(_ kind: Kind, in browser: Browser, group: [Tab] = [], folder: Nest? = nil,
                     index: Int? = nil, around: Tab? = nil, before: UUID? = nil) -> Plan? {
        let row = browser.tabs
        // A delayed menu or drop can refer to a replaced page. Match live
        // instances, not just their IDs, before expanding split selections.
        var ranks: [ObjectIdentifier: Int] = [:]
        for (i, tab) in group.enumerated() where !tab.gone {
            let key = ObjectIdentifier(tab)
            if ranks[key] == nil { ranks[key] = i + 1 }
        }
        let includeMate = kind == .keep || kind == .release || kind == .newToday
        let direct = kind == .fileToday || kind == .unfileToday
        let root = (kind == .keep || kind == .landKept) && index == nil ? folder?.chain.first : nil
        let head = root.flatMap { top -> UUID? in
            guard top.parent == nil, let head = top.stand?.before,
                  browser.folderBook.empties.contains(where: { $0 === top }) else { return nil }
            return head
        }
        var memberships: [ObjectIdentifier: (within: Bool, underRoot: Bool)] = [:]
        let input = row.map { tab in
            let picked = ranks[ObjectIdentifier(tab)] ?? 0
            var mate = row.count
            if picked != 0, includeMate, let pair = browser.pair(of: tab.id) {
                mate = browser.browserCore.find(pair.other(than: tab.id), in: row) ?? row.count
            }
            var within = false, underRoot = false
            if let nest = tab.nest, let folder {
                let key = ObjectIdentifier(nest)
                if let known = memberships[key] {
                    (within, underRoot) = known
                } else {
                    within = direct ? nest === folder : nest.within(folder)
                    underRoot = head != nil && root.map { nest.within($0) } == true
                    memberships[key] = (within, underRoot)
                }
            }
            return PhantomFilingTab(pick: picked, mate: mate, pin: tab.pin != nil, kept: tab.kept,
                                    keepable: includeMate && tab.keepable, bench: tab.bench,
                                    within: within, under_root: underRoot, head: head == tab.id)
        }
        let anchor: Int
        if let around { anchor = row.firstIndex { $0 === around } ?? row.count }
        else if let before { anchor = browser.browserCore.find(before, in: row) ?? row.count }
        else { anchor = -1 }
        let request = PhantomFilingRequest(kind: kind.rawValue, indexed: index != nil, index: index ?? 0, anchor: anchor)
        var slots = [Int](repeating: 0, count: row.count)
        let run = phantom_file_tabs(input, row.count, request, &slots)
        guard run.count > 0 else { return nil }
        let ordered = slots.map { row[$0] }
        return Plan(row: ordered, members: ordered[run.start..<(run.start + run.count)])
    }
}
#endif
