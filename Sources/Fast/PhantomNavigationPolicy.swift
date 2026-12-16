#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// Rust requests small ranges for a shortcut. Each range uses the same
/// visibility rules as a complete snapshot and keeps no live handles.
@MainActor
struct PhantomNavigationPolicy {
    private let row: [PhantomNavigationTab]
    private let paths: [Bool]

    init(count: Int, place: (Int) -> Folders.Place?, sealed: (Int) -> Bool, open: (String) -> Bool) {
        var paths: [Bool] = []
        row = (0..<count).map { i in
            let locked = sealed(i)
            let item = locked ? nil : place(i)
            let bare = item?.bare == true
            let visible = bare || (item.map { open($0.folder) } ?? true)
            if visible, !bare, let item {
                for id in item.chain { paths.append(open(id)) }
            }
            return PhantomNavigationTab(end: paths.count, sealed: locked, bare: bare,
                                        shown: item?.shown == true, open: visible)
        }
        self.paths = paths
    }

    static func targets(_ tabs: [Tab], folders: Folders, from: Int = 0,
                        direction: Int = 0, limit: Int = 1) -> [Int] {
        // Many steps reach an ordinary tab immediately. Only index folders
        // when we reach one, once for all the batches of this key press.
        var states: [String: Bool] = [:]
        var indexed = false
        func open(_ id: String) -> Bool {
            if !indexed {
                let opened = folders.open
                for folder in folders.folders where states[folder.id] == nil {
                    states[folder.id] = Folders.isOpen(folder, among: opened)
                }
                indexed = true
            }
            return states[id] ?? folders.open.contains(id)
        }
        let agents = Agents.shared
        return targets(count: tabs.count, from: from, direction: direction, limit: limit,
                       place: { folders.place(of: tabs[$0]) }, sealed: { agents.sealed(tabs[$0]) }, open: open)
    }

    static func targets(count: Int, from: Int = 0, direction: Int = 0, limit: Int = 1,
                        place: (Int) -> Folders.Place?, sealed: (Int) -> Bool, open: (String) -> Bool) -> [Int] {
        guard count > 0, limit >= 0, from >= 0 else { return [] }
        var walk = phantom_key_walk(count, from, direction, limit)
        let capacity = walk.target
        var result = [Int](repeating: 0, count: capacity)
        while walk.length > 0 {
            let start = walk.start
            let batch = Self(count: walk.length, place: { place(start + $0) },
                             sealed: { sealed(start + $0) }, open: open)
            phantom_key_feed(&walk, batch.row, batch.row.count, batch.paths, batch.paths.count,
                             &result, capacity)
        }
        result.removeLast(capacity - walk.filled)
        return result
    }

    func passed() -> [Bool] {
        var skip = [Bool](repeating: true, count: row.count)
        _ = phantom_navigation(row, row.count, paths, paths.count, &skip, nil)
        return skip
    }

    func numberable() -> [Int] {
        var slots = [Int](repeating: 0, count: row.count)
        let used = phantom_navigation(row, row.count, paths, paths.count, nil, &slots)
        slots.removeLast(slots.count - used)
        return slots
    }

    nonisolated static func numbered(_ index: Int, among open: [Int], count: Int) -> Int? {
        guard count > 0 else { return nil }
        let at = phantom_numbered(index, open, open.count, count)
        return at < count ? at : nil
    }

    static func drag(_ tab: Tab, in browser: Browser, requested: Int, nudge: Bool)
        -> (from: Int, target: Int, mate: Tab.ID?)? {
        let row = browser.tabs
        guard !tab.gone, let from = browser.browserCore.find(tab.id, in: row), row[from] === tab else { return nil }
        let mate = browser.pair(of: tab.id).flatMap { browser.browserCore.find($0.other(than: tab.id), in: row) }
        let target = phantom_drag_target(row.count, browser.pinnedCount, from, mate ?? row.count,
                                         tab.pin != nil, nudge, requested)
        guard target < row.count else { return nil }
        return (from, target, mate.map { row[$0].id })
    }

    /// Return a single suffix, leaving the latest batch whole and retaining
    /// empty-folder Undo records even when there are no tabs to restore.
    static func trim(_ list: [Browser.Ghost], in browser: Browser)
        -> (ghosts: [Browser.Ghost], added: Set<UUID>, tidied: [UUID]) {
        let previous = browser.ghosts.map { PhantomID(bytes: $0.id.uuid) }
        var entries = list.map {
            PhantomClosedTab(id: PhantomID(bytes: $0.id.uuid), batch: PhantomID(bytes: ($0.batch ?? $0.id).uuid),
                             batched: $0.batch != nil, added: false)
        }
        let ids = browser.tidied
        var batches = ids.map {
            PhantomTidyBatch(id: PhantomID(bytes: $0.uuid), empty: browser.clearedEmptyFolders[$0] != nil, keep: false)
        }
        let start = phantom_trim_ghosts(&entries, list.count, previous, previous.count, &batches, ids.count)
        var added = Set<UUID>()
        for i in start..<list.count where entries[i].added { added.insert(list[i].id) }
        let retained = ids.indices.compactMap { batches[$0].keep ? ids[$0] : nil }
        return (start == 0 ? list : Array(list[start...]), added, retained)
    }
}
#endif
