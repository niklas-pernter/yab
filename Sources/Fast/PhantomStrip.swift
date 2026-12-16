#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// Geometry borrows numeric folder paths for a single pass. Tab and
/// folder identities, fonts and all gesture state stay in the window.
@MainActor
enum PhantomStrip {
    typealias Point = PhantomStripPoint
    typealias Positions = (tabs: [Tab.ID: CGFloat], folders: [String: CGFloat])

    static func layout(_ order: [Tab], folders: Folders, each: CGFloat, widths: StripWidths?,
                       active: Tab.ID?, away: Set<Tab.ID>, held: Tab.ID?, group: Set<Tab.ID>,
                       pin: Bool?, kept: Bool, out: Bool, nest: UUID?) -> Positions? {
        let byID = Dictionary(folders.folders.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let open = folders.open
        var slots = [Folders.line: 0]
        var heads = [PhantomStripFolder(width: Double(KeptDivider.width), x: 0, placed: false)]
        func slot(_ key: String) -> Int {
            if let slot = slots[key] { return slot }
            let index = heads.count
            slots[key] = index
            let width: CGFloat
            if let folder = byID[key] {
                width = Folders.isOpen(folder, among: open) ? StripWidths.pillWidth(StripItem.name(folder))
                    : widths?.outer ?? Metrics.tabWidth
            } else {
                width = each
            }
            heads.append(PhantomStripFolder(width: Double(width), x: 0, placed: false))
            return index
        }
        let empty = folders.empties.map { nest in
            let width = nest.open ? StripWidths.pillWidth(nest.name) : widths?.outer ?? each
            return PhantomStripEmpty(slot: slot(nest.key), width: Double(width))
        }
        var paths: [Int] = []
        if let nest {
            if let target = folders.nest(nest) {
                for ancestor in target.chain { paths.append(slot(ancestor.key)) }
            } else {
                paths.append(slot(Nest.key(nest)))
            }
        }
        let sizes = PhantomStripWidths(outer: Double(widths?.outer ?? each), inner: Double(widths?.inner ?? each),
                                       active_inner: Double(widths?.activeInner ?? each), active_outer: Double(widths?.activeOuter ?? each),
                                       content: 0)
        let plan = PhantomStripPlan(widths: sizes, gap: Double(Metrics.tabGap), pin: Double(Metrics.pinWidth),
                                    more: Double(StripWidths.moreWidth), start: 0, length: paths.count,
                                    planned: pin != nil, pinned: pin == true, kept: kept, out: out)
        var input: [PhantomStripTab] = []
        input.reserveCapacity(order.count)
        for tab in order {
            var t = PhantomStripTab()
            t.away = away.contains(tab.id)
            if !t.away {
                t.pin = tab.pin != nil
                t.kept = tab.kept
                t.held = tab.id == held
                t.grouped = group.contains(tab.id)
                t.active = tab.id == active
                t.shown = true
                if let place = folders.place(of: tab) {
                    t.start = paths.count
                    if place.chain.isEmpty { paths.append(slot(place.folder)) }
                    else { for key in place.chain { paths.append(slot(key)) } }
                    t.length = paths.count - t.start
                    t.shown = place.shown
                    t.more = place.more > 0
                }
            }
            input.append(t)
        }
        let headCount = heads.count
        guard phantom_strip_layout(&input, order.count, &heads, headCount, paths, paths.count, empty, empty.count, plan)
        else { return nil }
        var tabs: [Tab.ID: CGFloat] = [:]
        tabs.reserveCapacity(order.count)
        for i in input.indices where !input[i].away { tabs[order[i].id] = CGFloat(input[i].x) }
        var made: [String: CGFloat] = [:]
        for (key, index) in slots where heads[index].placed { made[key] = CGFloat(heads[index].x) }
        return (tabs, made)
    }

    /// Parked rows already have the ordered set of visible heads per tab.
    static func items(_ tabs: [Tab], places: [Tab.ID: Folders.Place], byID: [String: Folders.Folder]) -> [StripItem]? {
        var heads: [Folders.Folder] = []
        var input: [PhantomStripTab] = []
        input.reserveCapacity(tabs.count)
        var more = 0
        for tab in tabs {
            var t = PhantomStripTab()
            t.pin = tab.pin != nil
            t.kept = tab.kept
            t.shown = true
            if !t.pin, let place = places[tab.id], byID[place.folder] != nil {
                t.start = heads.count
                for key in place.heads { if let head = byID[key] { heads.append(head) } }
                t.length = heads.count - t.start
                t.shown = place.shown
                t.more = place.more > 0
                if t.more { more += 1 }
            }
            input.append(t)
        }
        let capacity = tabs.count + heads.count + more + 1
        var rows = [PhantomStripItem](repeating: PhantomStripItem(), count: capacity)
        let count = phantom_strip_items(input, input.count, heads.count, &rows, capacity)
        guard (0...capacity).contains(count) else { return nil }
        var result: [StripItem] = []
        result.reserveCapacity(count)
        for row in rows.prefix(count) {
            switch row.kind {
            case 0:
                let tab = tabs[row.slot]
                let folder = input[row.slot].pin ? nil : places[tab.id].flatMap { byID[$0.folder]?.id }
                result.append(.tab(tab, folder: folder))
            case 1: result.append(.folder(heads[row.slot]))
            case 2:
                guard let place = places[tabs[row.slot].id] else { return nil }
                result.append(.more(place.folder, place.more))
            case 3: result.append(.stroke)
            default: return nil
            }
        }
        return result
    }

    static func points(_ loose: [Tab], folders: Folders, slots: (tabs: [Tab.ID: Int], folders: [String: Int]),
                       places: Positions) -> [Point] {
        var points: [Point] = []
        points.reserveCapacity(slots.folders.count + loose.count)
        for (key, slot) in slots.folders {
            if let x = places.folders[key] { points.append(Point(key: slot, value: Double(x), folder: true)) }
        }
        for tab in loose {
            guard let slot = slots.tabs[tab.id], folders.place(of: tab)?.shown ?? true,
                  let x = places.tabs[tab.id] else { continue }
            points.append(Point(key: slot, value: Double(x), folder: false))
        }
        let size = points.count
        let count = phantom_strip_points(&points, size)
        points.removeLast(size - count)
        return points
    }

    static func slot(_ points: [Point], leading: CGFloat, each: CGFloat) -> Double {
        phantom_strip_slot(points, points.count, Double(leading), Double(each + Metrics.tabGap))
    }
}
#endif
