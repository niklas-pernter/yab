#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// One synchronous refresh. Swift retains every Nest and applies repairs
/// before the tree snapshot is taken. No saved UUID stands for a live Nest.
@MainActor
struct PhantomFolderRefresh {
    let keeping: Bool
    let line: Bool
    let candidates: [Tab]
    let unread: [UUID: Bool]

    init(_ tabs: [Tab], pairs: [Pair]) {
        var folders: [Nest] = []
        var slots: [ObjectIdentifier: Int] = [:]
        func slot(_ nest: Nest?) -> Int {
            guard let nest else { return -1 }
            let key = ObjectIdentifier(nest)
            if let index = slots[key] { return index }
            let index = folders.count
            slots[key] = index
            folders.append(nest)
            return index
        }

        var marks: [UUID: Bool] = [:]
        var row: [PhantomFolderMember] = []
        row.reserveCapacity(tabs.count)
        for tab in tabs {
            if let mark = tab.unread { marks[tab.id] = mark.failed }
            row.append(PhantomFolderMember(id: PhantomID(bytes: tab.id.uuid), folder: slot(tab.nest),
                                           kept: tab.kept, pin: tab.pin != nil, visitor: tab.homeSpace != nil,
                                           bench: tab.bench, unavailable: tab.kept && (tab.shy || tab.address == nil),
                                           live: tab.live != nil, task: tab.bench || tab.began != nil || tab.answering != nil,
                                           detach: false))
        }
        // Discover ancestors once per object, including malformed cycles.
        var nodes: [PhantomFolderNode] = []
        nodes.reserveCapacity(folders.count)
        while nodes.count < folders.count {
            let nest = folders[nodes.count]
            nodes.append(PhantomFolderNode(parent: slot(nest.parent), today: nest.today,
                                           ordinary: nest.ordinaryToday, permanent: nest.staysAlone,
                                           live: nest.live != nil))
        }
        let splits = pairs.map { PhantomPair(first: PhantomID(bytes: $0.first.uuid), second: PhantomID(bytes: $0.second.uuid)) }
        let summary = phantom_folder_settle(&nodes, folders.count, &row, tabs.count, splits, splits.count, Nest.deepest)
        if summary.changes {
            for i in nodes.indices where nodes[i].parent == -1 && folders[i].parent != nil {
                folders[i].parent = nil
            }
            for i in row.indices {
                let item = row[i], tab = tabs[i]
                if item.kept != tab.kept { tab.kept = item.kept }
                if item.detach { LiveFolders.shared.takenOut(tab) }
                let nest = item.folder == -1 ? nil : folders[item.folder]
                if tab.nest !== nest { tab.nest = nest }
            }
        }
        keeping = summary.keeping
        line = summary.line
        unread = marks
        var tasks: [Tab] = []
        if summary.tasks != 0 {
            tasks.reserveCapacity(summary.tasks)
            for i in row.indices where row[i].task { tasks.append(tabs[i]) }
        }
        candidates = tasks
    }
}
#endif
