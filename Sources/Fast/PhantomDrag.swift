#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// A drag pass borrows the current native objects. No tab, folder or
/// gesture reference is retained by Rust after computing the result.
@MainActor
enum PhantomDrag {
    static func landing(_ options: [Folders.Landing], rest: [Tab], held: Tab, task: Bool, joined: Bool,
                        from: Int, want: Double, deep: Int?, folders: Folders, emptyRows: Int) -> Folders.Landing? {
        let stood = folders.stands(in: rest)
        let request = PhantomDragRequest(from: from, line_rows: Folders.lineRows + emptyRows + stood.end.count,
                                        want: want, deep: deep ?? -1)
        let places = folders.places
        let away = folders.away
        let all = folders.folders
        var keys: [String: Int] = [:]
        var tails: [Int] = []
        var paths: [Int] = []
        func key(_ id: String) -> Int {
            if let slot = keys[id] { return slot }
            let slot = tails.count
            keys[id] = slot
            tails.append(0)
            return slot
        }
        for (id, trail) in folders.trail where id != folders.carried && folders.folder(id)?.nest?.open == true {
            let slot = key(id)
            tails[slot] = trail.count
        }
        var row: [PhantomDragRow] = []
        row.reserveCapacity(rest.count)
        for (i, tab) in rest.enumerated() {
            var entry = PhantomDragRow()
            entry.start = paths.count
            entry.run = -1
            entry.kept = tab.kept
            if !stood.before.isEmpty, tab.kept {
                let run = folders.run(tab)
                if let nests = stood.before[run] {
                    entry.run = key(run)
                    entry.standing = nests.count
                }
            }
            if joined, i > 0, let pair = folders.browser?.pair(of: tab.id) {
                entry.second = pair.second == tab.id && pair.first == rest[i - 1].id
            }
            if let place = places[tab.id] {
                entry.shown = place.shown
                entry.more = place.more > 0
                entry.bare = place.bare
                entry.trail = !place.chain.isEmpty
                if place.chain.isEmpty {
                    if !place.bare { paths.append(key(place.folder)) }
                } else {
                    for id in place.chain { paths.append(key(id)) }
                }
            } else {
                entry.shown = !entry.second && !away.contains(tab.id)
            }
            entry.length = paths.count - entry.start
            row.append(entry)
        }

        // A nest can be an option at many boundaries. Share its complete
        // path and depth rather than looking up all its parents each time.
        var nests: [UUID: Nest] = [:]
        for folder in all {
            if let nest = folder.nest, nests[nest.id] == nil { nests[nest.id] = nest }
        }
        var chains: [UUID: Range<Int>] = [:]
        var candidates: [PhantomDragOption] = []
        candidates.reserveCapacity(options.count)
        let kept = held.kept, parent = held.nest?.id
        for option in options {
            var candidate = PhantomDragOption()
            candidate.index = option.index
            candidate.kept = option.kept
            candidate.same = option.kept == kept && option.nest == parent && !option.out
            if let id = option.nest {
                candidate.depth = nests[id]?.depth ?? 0
                candidate.nested = true
            }
            if let id = option.nest, !(folders.shut && option.kept) {
                if chains[id] == nil {
                    let start = paths.count
                    if let nest = nests[id] ?? folders.nest(id) {
                        for node in nest.chain { paths.append(key(node.key)) }
                    } else {
                        paths.append(key(Nest.key(id)))
                    }
                    chains[id] = start..<paths.count
                }
                if let range = chains[id] {
                    candidate.start = range.lowerBound
                    candidate.length = range.count
                }
            } else if task, !option.out, let place = places[held.id] {
                candidate.start = paths.count
                candidate.length = 1
                paths.append(key(place.folder))
            }
            candidates.append(candidate)
        }
        let plan = phantom_drag_landing(row, row.count, candidates, candidates.count, paths, paths.count,
                                        tails, tails.count, request)
        guard options.indices.contains(plan.choice) else { return nil }
        var answer = options[plan.choice]
        answer.slot = plan.slot
        return answer
    }

    typealias Slots = (tabs: [Tab.ID: Int], folders: [String: Int])

    static func shifts(now: Slots, then: Slots) -> ColumnHand.Shifts {
        var moves: [PhantomDragShift] = []
        moves.reserveCapacity(now.tabs.count + now.folders.count)
        var tabs: [Tab.ID] = []
        tabs.reserveCapacity(now.tabs.count)
        var folders: [String] = []
        for (id, slot) in now.tabs {
            tabs.append(id)
            moves.append(PhantomDragShift(from: slot, to: then.tabs[id] ?? slot, delta: 0))
        }
        for (id, slot) in now.folders {
            guard let to = then.folders[id] else { continue }
            folders.append(id)
            moves.append(PhantomDragShift(from: slot, to: to, delta: 0))
        }
        let n = moves.count
        phantom_drag_shifts(&moves, n, now.folders[Folders.line] ?? -1, then.folders[Folders.line] ?? -1,
                            Double(ColumnLayout.step), Double(SideBar.lineShort))
        var shiftedTabs: [Tab.ID: CGFloat] = [:], shiftedFolders: [String: CGFloat] = [:]
        shiftedTabs.reserveCapacity(tabs.count)
        for (i, id) in tabs.enumerated() { shiftedTabs[id] = CGFloat(moves[i].delta) }
        for (i, id) in folders.enumerated() { shiftedFolders[id] = CGFloat(moves[tabs.count + i].delta) }
        return (shiftedTabs, shiftedFolders)
    }

    static func pins(_ pins: [Tab], from: Int, to: Int, width: CGFloat, top: CGFloat) -> [ObjectIdentifier: CGSize] {
        guard !pins.isEmpty, from != to else { return [:] }
        let grid = ColumnLayout.grid(count: pins.count, width: width)
        var deltas = [PhantomDragDelta](repeating: PhantomDragDelta(), count: pins.count)
        phantom_drag_pins(&deltas, pins.count, from, to, grid.cols, Double(grid.width), Double(grid.height),
                          Double(SideBar.pinGap), Double(top))
        var shifts: [ObjectIdentifier: CGSize] = [:]
        for (i, delta) in deltas.enumerated() where delta.x != 0 || delta.y != 0 {
            shifts[ObjectIdentifier(pins[i])] = CGSize(width: delta.x, height: delta.y)
        }
        return shifts
    }

    static func herd(_ cells: [ColumnLayout.Cell], members: Set<Tab.ID>, gap: Int?, y: CGFloat,
                     staying: UUID?, folders: Folders) -> (index: Int, nest: Nest?)? {
        var input: [PhantomDragCell] = []
        var targets: [PhantomDragTarget] = []
        var nests: [Nest] = []
        func target(_ nest: Nest, at offset: Int) {
            nests.append(nest)
            targets.append(PhantomDragTarget(offset: offset, staying: staying == nest.id))
        }
        input.reserveCapacity(cells.count)
        for cell in cells {
            let start = targets.count
            var line = false
            switch cell {
            case .tab(let tab):
                if members.contains(tab.id) { continue }
                if let place = folders.place(of: tab) {
                    for (offset, id) in place.heads.enumerated() {
                        if let nest = folders.folder(id)?.nest, !nest.open { target(nest, at: offset) }
                    }
                }
            case .empty(let nest): target(nest, at: 0)
            case .line: line = folders.lined
            case .gap: break
            }
            input.append(PhantomDragCell(rows: ColumnLayout.rows(cell, folders: folders),
                                         targets: targets.count - start, line: line))
        }
        let result = phantom_drag_herd(input, input.count, targets, targets.count, gap ?? -1, Double(y),
                                       Double(ColumnLayout.step), Double(ColumnLayout.lineStep))
        guard result.index >= 0 else { return nil }
        return (result.index, nests.indices.contains(result.target) ? nests[result.target] : nil)
    }
}
#endif
