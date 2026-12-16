#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// The original entry slots stay fixed until Pair.restore has translated
/// both halves. Only eligible entries can claim a live ID or create a nest.
@MainActor
struct PhantomRestore {
    let returning: [PhantomSessionRows.Restored?]
    private let rows: [PhantomRestoreTab]
    private let folders: [Nest?]
    private let selection: PhantomRestoreSelection

    init(_ entries: [Session.Entry], keyed: Int, mail: Bool, shared: Bool = false,
         front: Int? = nil, fresh: Bool = false) {
        var keys: [String: Int] = [:]
        func key(_ id: String) -> Int {
            if let number = keys[id] { return number }
            let number = keys.count + 1
            keys[id] = number
            return number
        }
        var path: [Int] = []
        var steps: [Session.Step] = []
        var urls: [URL?] = []
        urls.reserveCapacity(entries.count)
        var tabs: [PhantomRestoreTab] = []
        tabs.reserveCapacity(entries.count)
        for entry in entries {
            let url = URL(string: entry.url)
            urls.append(url)
            let start = path.count
            if let parents = entry.folderPath {
                for step in parents.suffix(Nest.deepest - 1) {
                    path.append(key(step.id))
                    steps.append(step)
                }
            }
            tabs.append(PhantomRestoreTab(
                folder: entry.folder.map(key) ?? 0, start: start, count: path.count - start,
                valid: url != nil, mail: url.map { MailPage.isMail($0) } ?? false,
                pin: entry.pin != nil, kept: entry.kept == true, today: entry.folderToday == true,
                ordinary: entry.folderOrdinaryToday == true, search: entry.folderSearch != nil,
                linked: entry.folderLinked == true, live: entry.folderLive != nil,
                include: false, keyed: false, shared: false))
        }
        var nests = [PhantomRestoreFolder](repeating: PhantomRestoreFolder(), count: keys.count)
        let options = PhantomRestoreOptions(keyed: max(0, keyed), depth: Nest.deepest, active: front ?? 0,
                                            selected: front != nil, fresh: fresh, mail: mail, shared: shared)
        selection = phantom_restore_rows(&tabs, entries.count, &path, steps.count, &nests, keys.count, options)
        rows = tabs
        returning = PhantomSessionRows.identify(entries, urls: urls, plan: tabs)
        folders = Self.makeFolders(nests, entries: entries, steps: steps)
    }

    /// Build each object once. An ancestor may be declared on a child
    /// before any tab in the ancestor itself appears in the row.
    private static func makeFolders(_ plan: [PhantomRestoreFolder], entries: [Session.Entry],
                                    steps: [Session.Step]) -> [Nest?] {
        var folders = [Nest?](repeating: nil, count: plan.count + 1)
        for (slot, record) in plan.enumerated() where record.source > 0 {
            let nest: Nest
            if record.step {
                let step = steps[record.source - 1]
                nest = Nest(id: UUID(uuidString: step.id) ?? UUID(), name: step.name, open: step.open ?? true)
                if record.marks == 0 {
                    nest.customMark = step.mark
                    nest.color = step.color
                }
            } else {
                let entry = entries[record.source - 1]
                let search = record.search ? entry.folderSearch : nil
                let name = entry.folderName ?? search.map { Research.name($0) } ?? "Folder"
                nest = Nest(id: entry.folder.flatMap(UUID.init(uuidString:)) ?? UUID(), name: name,
                            open: entry.folderOpen ?? true, search: search)
            }
            if record.marks > 0 {
                let entry = entries[record.marks - 1]
                nest.customMark = entry.folderMark
                nest.color = entry.folderColor
            }
            if record.live > 0 { nest.live = entries[record.live - 1].folderLive }
            nest.linked = record.linked
            nest.ordinaryToday = record.ordinary
            nest.fleeting = record.fleeting
            folders[slot + 1] = nest
        }
        for (slot, record) in plan.enumerated() where record.parent > 0 {
            folders[slot + 1]?.parent = folders[record.parent]
        }
        return folders
    }

    func apply(_ entry: Session.Entry, at index: Int, to tab: Tab) {
        let row = rows[index]
        if row.pin { tab.pin = entry.pin ?? tab.monogram }
        if row.shared { tab.everywhere = returning[index]?.key ?? tab.id }
        tab.customMark = entry.customMark
        tab.name = entry.name
        if let seen = entry.seen { tab.touch(at: Date(timeIntervalSince1970: seen)) }
        tab.visits = entry.visits ?? 0
        tab.arrive(at: entry.depth)
        if row.kept {
            tab.kept = true
            tab.live = entry.live
        }
        if row.folder != 0 { tab.nest = folders[row.folder] }
    }

    func keptKey(at index: Int) -> UUID? {
        rows[index].keyed ? returning[index]?.key : nil
    }

    func parked(_ tabs: [Tab], pairs: [Pair], made: [Int: UUID]) -> Parked {
        Parked(tabs: tabs, active: made[selection.active], pairs: pairs,
               sharedFront: selection.shared < 0 ? nil : selection.shared, fresh: selection.fresh)
    }

    /// Sync and live edits can use two keys for the very same object.
    /// Assign those aliases one key before validating the path.
    static func path(_ steps: [Session.Step], of child: Nest, in nests: [String: Nest]) -> [Session.Step] {
        let suffix = steps.suffix(Nest.deepest - 1)
        var known = [ObjectIdentifier(child): 1]
        var new: [String: Int] = [:]
        var keys = suffix.map { step -> Int in
            let next = known.count + new.count + 1
            if let nest = nests[step.id] {
                let id = ObjectIdentifier(nest)
                if let key = known[id] { return key }
                known[id] = next
            } else {
                if let key = new[step.id] { return key }
                new[step.id] = next
            }
            return next
        }
        phantom_restore_path(&keys, suffix.count, 1, Nest.deepest)
        return zip(suffix, keys).compactMap { step, key in key == 0 ? nil : step }
    }
}
#endif
