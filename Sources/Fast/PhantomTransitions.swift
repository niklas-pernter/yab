#if PHANTOM_RUST
import Foundation
import PhantomTabs

@MainActor
enum PhantomTransitions {
    struct Departure {
        var moving: [Tab] = []
        var places: [Int] = []
        var going: [Pair] = []
        var whole: [UUID: Nest] = [:]
        var alreadyPinned = false
        var target: Int?
    }

    /// A Nest can be rebuilt with its old UUID. Use object identity for
    /// ancestry, as Nest.within does. Send each distinct chain only once.
    static func depart(_ tabs: [Tab], pairs: [Pair], picked: Set<UUID>,
                       movable: (Tab) -> Bool, shared: (Tab) -> Bool) -> Departure {
        var folders: [Nest] = []
        var indices: [ObjectIdentifier: Int] = [:]
        var paths: [Int] = []
        var cached: [ObjectIdentifier: Range<Int>] = [:]
        func path(for nest: Nest) -> Range<Int> {
            let key = ObjectIdentifier(nest)
            if let path = cached[key] { return path }
            let start = paths.count
            for node in nest.chain {
                let id = ObjectIdentifier(node)
                if let index = indices[id] { paths.append(index) }
                else {
                    paths.append(folders.count)
                    indices[id] = folders.count
                    folders.append(node)
                }
            }
            let result = start..<paths.count
            cached[key] = result
            return result
        }

        var row = tabs.map { tab in
            let range = tab.nest.map(path) ?? (0..<0)
            return PhantomDeparture(id: PhantomID(bytes: tab.id.uuid), start: range.lowerBound, length: range.count,
                                    movable: movable(tab), shared: shared(tab), bench: tab.bench,
                                    requested: picked.contains(tab.id), moving: false, whole: -1)
        }
        let links = pairs.map { PhantomPair(first: PhantomID(bytes: $0.first.uuid), second: PhantomID(bytes: $0.second.uuid)) }
        var going = [Bool](repeating: false, count: pairs.count)
        let plan = phantom_departure(&row, tabs.count, links, links.count, paths, paths.count, &going)
        var result = Departure()
        result.alreadyPinned = plan.already_pinned
        result.target = plan.target >= 0 ? plan.target : nil
        result.going = pairs.indices.compactMap { going[$0] ? pairs[$0] : nil }
        for i in row.indices where row[i].moving {
            result.places.append(i)
            result.moving.append(tabs[i])
            if folders.indices.contains(row[i].whole) { result.whole[tabs[i].id] = folders[row[i].whole] }
        }
        return result
    }

    /// Use the actual objects produced by the destination profile. The
    /// first arrival may be different from the first tab in display order.
    static func arrival(_ existing: [Tab], adding tabs: [Tab], active: UUID?, top: Bool)
        -> (row: [Tab], active: UUID?, blanks: [Tab]) {
        var entries: [PhantomArrival] = []
        entries.reserveCapacity(existing.count + tabs.count)
        var blanks: [Tab] = []
        for tab in existing {
            let discard = tab.isBlank && !tab.bench
            if discard { blanks.append(tab) }
            entries.append(PhantomArrival(pin: tab.pin != nil, kept: tab.kept, discard: discard, active: tab.id == active))
        }
        for tab in tabs {
            entries.append(PhantomArrival(pin: tab.pin != nil, kept: tab.kept, discard: false, active: tab.id == active))
        }
        var slots = [Int](repeating: 0, count: entries.count)
        let plan = phantom_arrival(entries, entries.count, existing.count, top, &slots)
        let row = slots.prefix(plan.count).map { $0 < existing.count ? existing[$0] : tabs[$0 - existing.count] }
        return (row, plan.kept_active ? active : tabs.first?.id, blanks)
    }

    private struct SourceBuffers {
        var links: [PhantomSourceLink] = []
        var live: [PhantomID] = []
    }
    private static var spare = SourceBuffers()

    static func refreshSources(_ browser: Browser) {
        let tabs = browser.tabs, outside = browser.outside
        // Borrow storage only. A toolbar notification can reenter this method.
        var buffers = SourceBuffers()
        swap(&buffers, &spare)
        defer {
            buffers.links.removeAll(keepingCapacity: true)
            buffers.live.removeAll(keepingCapacity: true)
            spare = buffers
        }
        var first: UUID?
        var multiple = false
        func collect(_ row: [Tab], offset: Int) {
            for (index, tab) in row.enumerated() {
                guard let parent = tab.backLinkSource else { continue }
                let eligible = !tab.gone && tab.pin == nil && !tab.kept && !tab.bench
                if eligible && !multiple {
                    if let first { multiple = first != parent }
                    else { first = parent }
                }
                buffers.links.append(PhantomSourceLink(id: PhantomID(bytes: tab.id.uuid),
                    parent: PhantomID(bytes: parent.uuid), slot: offset + index,
                    eligible: eligible, available: tab.backSourceAvailable))
            }
        }
        collect(tabs, offset: 0)
        collect(outside, offset: tabs.count)
        let count = buffers.links.count
        guard count > 0 else { return }
        // A burst of opens from one page needs just one indexed lookup.
        if multiple {
            buffers.live.reserveCapacity(tabs.count + outside.count)
            for tab in tabs where !tab.gone { buffers.live.append(PhantomID(bytes: tab.id.uuid)) }
            for tab in outside where !tab.gone { buffers.live.append(PhantomID(bytes: tab.id.uuid)) }
        } else if let first, browser.liveBackSource(first) != nil {
            buffers.live.append(PhantomID(bytes: first.uuid))
        }
        let live = buffers.live
        let changed = phantom_source_links(&buffers.links, count, live, live.count)
        for link in buffers.links.prefix(changed) {
            let tab = link.slot < tabs.count ? tabs[link.slot] : outside[link.slot - tabs.count]
            tab.backSourceAvailable = link.available
        }
    }
}
#endif
