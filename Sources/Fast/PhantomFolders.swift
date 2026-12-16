#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// A single pass over the window supplies both folder membership and row
/// ordering. Paths are shared by tabs in the same folder. This snapshot
/// must be discarded when the row changes.
@MainActor
struct PhantomTree {
    private let tabs: [Tab]
    private var folders: [Nest] = []
    private var paths: [Int] = []
    private var row: [PhantomTreeTab] = []
    private var capacity = 0

    private(set) var awake: Set<UUID> = []
    private var alerts: [ObjectIdentifier: [UUID]] = [:]

    init(_ tabs: [Tab], collectAwake: Bool = false) {
        self.tabs = tabs
        var slots: [UUID: Int] = [:]
        var cached: [ObjectIdentifier: Range<Int>] = [:]
        var visitors: Set<Int> = []
        row.reserveCapacity(tabs.count)
        for tab in tabs {
            if let nest = tab.nest {
                if collectAwake && tab.kept && !tab.gone && !tab.unopened && (tab.builtPage != nil || tab.asleep) {
                    awake.insert(tab.id)
                }
                if tab.live?.callsOut == true {
                    let key = ObjectIdentifier(nest)
                    if (alerts[key]?.count ?? 0) < 3 { alerts[key, default: []].append(tab.id) }
                }
            }
            let visiting = tab.homeSpace != nil
            var path = 0..<0
            if let nest = tab.nest, tab.kept || nest.today {
                let key = ObjectIdentifier(nest)
                if let previous = cached[key] {
                    path = previous
                } else {
                    let start = paths.count
                    for node in nest.chain {
                        if let slot = slots[node.id] {
                            // A visiting copy can share the local folder's
                            // UUID. Only the local copy owns its header.
                            if !visiting, visitors.remove(slot) != nil { folders[slot] = node }
                            paths.append(slot)
                        } else {
                            if visiting { visitors.insert(folders.count) }
                            slots[node.id] = folders.count
                            paths.append(folders.count)
                            folders.append(node)
                        }
                    }
                    path = start..<paths.count
                    cached[key] = path
                }
            }
            if !visiting { capacity += path.count }
            let pinned = tab.pin != nil
            row.append(PhantomTreeTab(id: PhantomID(bytes: tab.id.uuid), start: path.lowerBound, length: path.count,
                                      pin: pinned, shared: pinned && tab.everywhere != nil, kept: tab.kept, visiting: visiting))
        }
    }

    // A minus suppresses the tabs under that ancestor. Paths already
    // describe the whole row, including the parents of nested folders.
    func suppressed(by ids: Set<UUID>) -> Set<UUID> {
        guard !ids.isEmpty else { return [] }
        let hidden = folders.map { ids.contains($0.id) }
        var result: Set<UUID> = []
        for (i, item) in row.enumerated() where item.length > 0 {
            if paths[item.start..<(item.start + item.length)].contains(where: { hidden[$0] }) {
                result.insert(tabs[i].id)
            }
        }
        return result
    }

    func nests() -> [Folders.Folder] {
        guard capacity > 0 else { return [] }
        var runs = [PhantomRun](repeating: PhantomRun(), count: folders.count)
        var members = [Int](repeating: 0, count: capacity)
        let used = phantom_nests(row, row.count, paths, paths.count, &runs, folders.count, &members, capacity)
        return runs.prefix(used).map { run in
            let folder = folders[run.folder]
            let ids = members[run.start..<(run.start + run.length)].map { tabs[$0].id }
            let asking: Set<UUID>
            if let live = folder.live, live.source != "routine", let matches = alerts[ObjectIdentifier(folder)] {
                asking = Set(matches)
            } else {
                asking = []
            }
            return Folders.Folder(id: folder.key, members: ids, asking: asking, nest: folder)
        }
    }

    func gather(tasks: [Folders.Folder], core: PhantomBrowserCore? = nil) -> [Tab]? {
        let ids = tasks.flatMap { $0.members.map { PhantomID(bytes: $0.uuid) } }
        var order = [Int](repeating: 0, count: tabs.count)
        let changed = core?.gather(row, paths: paths, tasks: ids, order: &order)
            ?? phantom_gather(row, row.count, paths, paths.count, ids, ids.count, &order)
        guard changed else { return nil }
        return order.map { tabs[$0] }
    }

    /// Only the winning membership produces a Place. Share the visible
    /// chain between every tab with the same parent.
    static func layout(_ folders: [Folders.Folder], isOpen: (Folders.Folder) -> Bool, folding: Set<String>,
                       carried: String?, active: UUID?, partner: UUID?, unpeeked: Set<UUID>, awake: Set<UUID>,
                       into placed: inout [UUID: Folders.Place]) -> Int? {
        var slots: [UUID: Int] = [:]
        for (slot, folder) in folders.enumerated() {
            guard let nest = folder.nest, slots.updateValue(slot, forKey: nest.id) == nil else { return nil }
        }
        var branches: [PhantomBranch] = []
        var paths: [Int] = []
        var leaves: [PhantomLeaf] = []
        branches.reserveCapacity(folders.count)
        leaves.reserveCapacity(folders.reduce(0) { $0 + $1.members.count })
        for folder in folders {
            let chain = folder.nest?.chain ?? []
            paths.append(contentsOf: chain.map { slots[$0.id] ?? folders.count })
            branches.append(PhantomBranch(depth: chain.count, count: folder.members.count, visible: 0, open: isOpen(folder),
                                          folding: folding.contains(folder.id), carried: folder.id == carried, head: false))
            for id in folder.members {
                leaves.append(PhantomLeaf(id: PhantomID(bytes: id.uuid), order: 0, asking: folder.asking.contains(id),
                                          awake: awake.contains(id), focused: id == active || id == partner,
                                          suppressed: unpeeked.contains(id), owner: false, shown: false, listed: false))
            }
        }
        let count = leaves.count
        let hidden = phantom_layout(&branches, folders.count, paths, paths.count, &leaves, count)
        guard hidden <= count else { return nil }

        var heads: [UUID: [String]] = [:]
        for i in folders.indices where branches[i].head {
            if let id = folders[i].members.first { heads[id, default: []].append(folders[i].id) }
        }
        var start = 0
        var member = 0
        for (i, folder) in folders.enumerated() {
            let end = start + branches[i].depth
            let rows = Array(paths[start..<end].lazy.filter { $0 < folders.count }.prefix(branches[i].visible).map { folders[$0].id })
            start = end
            for id in folder.members {
                let leaf = leaves[member]
                member += 1
                guard leaf.owner else { continue }
                placed[id] = Folders.Place(folder: folder.id, chain: rows, heads: heads[id] ?? [], shown: leaf.shown,
                                           order: leaf.order, listed: leaf.listed, depth: rows.count)
            }
        }
        return hidden
    }
}
#endif
