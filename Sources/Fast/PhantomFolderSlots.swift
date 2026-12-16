#if PHANTOM_RUST
import Foundation
import PhantomTabs

@MainActor
enum PhantomFolderSlots {
    static func plan(_ order: [Tab], folders: Folders, out: Tab.ID?, joined: Bool,
                     held: Tab.ID?, guise: Folders.Guise?, moved: Set<Tab.ID>,
                     keptAs: Set<Tab.ID>, todayAs: Set<Tab.ID>) -> PhantomDrag.Slots? {
        // All paths, standing folders and trailing empties use the same
        // dense key space. No strings or native objects cross into Rust.
        var ids: [String: Int] = [:]
        var nodes: [PhantomSlotFolder] = []
        var paths: [Int] = []
        func key(_ name: String) -> Int {
            if let existing = ids[name] { return existing }
            let index = nodes.count
            ids[name] = index
            nodes.append(PhantomSlotFolder())
            return index
        }
        func span(_ nests: [Nest]) -> PhantomSlotSpan {
            let start = paths.count
            for nest in nests { paths.append(key(nest.key)) }
            return PhantomSlotSpan(start: start, count: nests.count)
        }

        let stood = folders.stands(in: order, skip: moved.union(held.map { [$0] } ?? [])) { $0.id == guise?.nest }
        let block = span(folders.block.filter { $0.id != guise?.nest } + stood.end)
        let today = span(folders.todayBlock)
        let request = PhantomSlotPlan(block: block, today: today, line: key(Folders.line),
                                     new_tab: key(Folders.newTab), line_rows: Folders.lineRows)
        for (run, nests) in stood.before {
            let index = key(run)
            let range = span(nests)
            nodes[index].ahead = range
        }
        let todayAhead = folders.todayAhead.mapValues(span)
        let trail = folders.trail
        if !trail.isEmpty {
            var seen: Set<String> = []
            for folder in folders.folders where seen.insert(folder.id).inserted {
                guard let nests = trail[folder.id], folder.id != folders.carried, folder.nest?.open == true else { continue }
                let index = key(folder.id)
                let range = span(nests.filter { $0.id != guise?.nest })
                nodes[index].tail = range
            }
        }

        let pairs = joined ? (folders.browser?.pairs ?? []) : []
        let links = pairs.map { PhantomPair(first: PhantomID(bytes: $0.first.uuid), second: PhantomID(bytes: $0.second.uuid)) }
        let places = folders.places, away = folders.away
        var row: [PhantomSlotTab] = []
        row.reserveCapacity(order.count)
        for tab in order {
            let guised = tab.id == held ? guise : nil
            let place = places[tab.id]
            var entry = PhantomSlotTab()
            if !links.isEmpty { entry.id = PhantomID(bytes: tab.id.uuid) }
            entry.kept = guised?.kept ?? (!todayAs.contains(tab.id) && (tab.kept || keptAs.contains(tab.id)))
            entry.shown = true
            entry.run = -1
            entry.path.start = paths.count
            if let folder = guised?.nest {
                if let nest = folders.nest(folder) {
                    for node in nest.chain { paths.append(key(node.key)) }
                } else {
                    paths.append(key(Nest.key(folder)))
                }
                entry.more = tab.id != out && (place?.more ?? 0) > 0
            } else if tab.id == out || (guised != nil && place.map { Nest.isKey($0.folder) } == true) {
                // Removed from the current folder for this proposed move.
            } else if let place {
                entry.shown = place.shown
                entry.more = place.more > 0
                if !place.bare {
                    if place.chain.isEmpty { paths.append(key(place.folder)) }
                    else { for name in place.chain { paths.append(key(name)) } }
                }
            } else {
                entry.shown = !away.contains(tab.id)
            }
            entry.path.count = paths.count - entry.path.start
            if entry.kept && !stood.before.isEmpty {
                if guised != nil && entry.path.count > 0 {
                    entry.run = paths[entry.path.start]
                } else {
                    let run = guised == nil ? folders.run(tab) : "tab:" + tab.id.uuidString
                    if stood.before[run] != nil { entry.run = ids[run] ?? -1 }
                }
            } else if !entry.kept, let before = todayAhead[tab.id] {
                entry.today = before
            }
            row.append(entry)
        }
        let count = row.count, folderCount = nodes.count
        guard phantom_folder_slots(&row, count, &nodes, folderCount, paths, paths.count, links, links.count, request) else {
            return nil
        }
        var tabs = [Tab.ID: Int](minimumCapacity: count)
        for index in row.indices { tabs[order[index].id] = row[index].slot }
        var made = [String: Int](minimumCapacity: folderCount)
        for (id, index) in ids where nodes[index].slot != -1 { made[id] = nodes[index].slot }
        return (tabs, made)
    }
}
#endif
