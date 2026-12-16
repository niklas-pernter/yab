#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// One main-actor snapshot per layout. Rust returns positions in these
/// arrays. AppKit keeps the actual tabs, nests, task labels and poses.
@MainActor
struct PhantomColumn {
    private let tabs: [Tab]
    private let folders: Folders
    private let forming: ColumnLayout.FolderFormation?
    private let empty: [Nest]
    private let headers: [Folders.Folder?]
    private let rows: [PhantomColumnRow]

    private static func links(_ pairs: [Pair]) -> [PhantomPair] {
        pairs.map { PhantomPair(first: PhantomID(bytes: $0.first.uuid), second: PhantomID(bytes: $0.second.uuid)) }
    }

    init?(_ browser: Browser, folders: Folders, shape: ColumnLayout.Shape? = nil) {
        let tabs = browser.tabs
        let justCells = shape == nil
        let shape = shape ?? ColumnLayout.Shape()
        let byID = Dictionary(folders.folders.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        var empty: [Nest] = []
        func span(_ nests: [Nest]) -> PhantomColumnSpan {
            let start = empty.count
            empty.append(contentsOf: nests)
            return PhantomColumnSpan(start: start, count: nests.count)
        }
        let ahead = folders.ahead.mapValues(span)
        let todayAhead = folders.todayAhead.mapValues(span)
        var trails: [PhantomColumnTrail] = []
        var members: [PhantomID] = []
        for (key, nests) in folders.trail {
            guard let folder = byID[key], let nest = folder.nest, nest.open, key != folders.carried,
                  nest.chain.dropLast().allSatisfy({ $0.open && $0.key != folders.carried }) else { continue }
            let range = PhantomColumnSpan(start: members.count, count: folder.members.count)
            members.append(contentsOf: folder.members.map { PhantomID(bytes: $0.uuid) })
            trails.append(PhantomColumnTrail(members: range, empty: span(nests), depth: nest.depth))
        }
        let request = PhantomColumnShape(block: span(folders.block), today: span(folders.todayBlock),
                                         row: Double(SideBar.row), line: Double(SideBar.line), gap: Double(SideBar.gap),
                                         insertion: shape.gap.map { max(0, $0) } ?? -1, lined: folders.lined,
                                         force_line: shape.lineComes, cells: justCells)
        let dust = browser.dustFolded, hidden = browser.dustFoldedRows
        var headers: [Folders.Folder?] = []
        var heads: [PhantomColumnHead] = []
        var input: [PhantomColumnTab] = []
        input.reserveCapacity(tabs.count)
        var more = 0
        for tab in tabs {
            var t = PhantomColumnTab()
            t.id = PhantomID(bytes: tab.id.uuid)
            t.held = shape.forming?.held == tab.id
            t.pin = tab.pin != nil
            if !t.pin {
                let place = folders.place(of: tab)
                t.kept = tab.kept
                t.shown = place?.shown ?? true
                t.listed = place?.listed ?? false
                if t.kept && !ahead.isEmpty, let run = ahead[folders.run(tab)] { t.ahead = run }
                if let before = todayAhead[tab.id] { t.today = before }
                if let place {
                    t.heads = PhantomColumnSpan(start: heads.count, count: place.heads.count)
                    if !justCells {
                        for key in place.heads {
                            let folder = byID[key]
                            headers.append(folder)
                            heads.append(PhantomColumnHead(present: folder != nil, hidden: !hidden.isEmpty && hidden.contains(DrawnRows.folder(key))))
                        }
                        if place.more > 0 {
                            more += 1
                            t.more = true
                            t.hide_more = !hidden.isEmpty && hidden.contains(DrawnRows.more(place.folder))
                        }
                    }
                }
                t.folded = shape.folded.contains(tab.id)
                t.out = shape.out.contains(tab.id)
                t.dust = dust.contains(tab.id)
                t.pinning = shape.pinning.contains(tab.id)
                t.skip = shape.skip == tab.id
                t.target = shape.forming?.target == tab.id
            }
            input.append(t)
        }
        let pairs = Self.links(browser.pairs)
        // Each tab can draw one main row, its heads and a More row.
        // Additional space covers the line, New Tab, gap and formation.
        let capacity = tabs.count + empty.count + heads.count + more + 6
        var out = [PhantomColumnRow](repeating: PhantomColumnRow(), count: capacity)
        let count = phantom_column_layout(input, input.count, pairs, pairs.count, heads, heads.count, trails, trails.count,
                                          members, members.count, request, &out, capacity)
        guard (0...capacity).contains(count) else { return nil }
        out.removeLast(capacity - count)
        self.tabs = tabs
        self.folders = folders
        forming = shape.forming
        self.empty = empty
        self.headers = headers
        rows = out
    }

    var cells: [ColumnLayout.Cell] {
        rows.map { row in
            switch row.kind {
            case 0: return .tab(tabs[row.slot])
            case 1: return .empty(empty[row.slot])
            case 2: return .line
            default: return .gap
            }
        }
    }

    func items() -> [ColumnItem]? {
        var result: [ColumnItem] = []
        result.reserveCapacity(rows.count)
        var childIndent: CGFloat = 0
        for (index, row) in rows.enumerated() {
            let id: String, kind: ColumnItem.Kind
            var indent: CGFloat = 0
            switch row.kind {
            case 0, 8:
                let tab = tabs[row.slot]
                id = (row.kind == 8 ? "choice child " : "") + tab.id.uuidString
                kind = row.mate == -1 ? .tab(tab) : .pair(tab, tabs[row.mate])
                indent = row.kind == 8 ? childIndent : CGFloat(folders.place(of: tab)?.depth ?? 0) * Folders.indent
            case 1:
                let nest = empty[row.slot]
                id = nest.key
                kind = .nest(nest, count: 0, over: nil)
                indent = CGFloat(max(0, nest.depth - 1)) * Folders.indent
            case 2: id = "line"; kind = .line
            case 3: id = "gap"; kind = .gap
            case 4: id = "new-tab"; kind = .newTab
            case 5:
                guard let folder = headers[row.slot] else { return nil }
                id = folder.id
                if let nest = folder.nest {
                    kind = .nest(nest, count: folder.members.count, over: folder.over)
                    indent = CGFloat(max(0, nest.depth - 1)) * Folders.indent
                } else {
                    kind = .task(folder, open: folders.isOpen(id))
                }
            case 6:
                guard let place = folders.place(of: tabs[row.slot]) else { return nil }
                id = "more " + place.folder
                kind = .more(place.folder, place.more)
                indent = Folders.indent
            case 7:
                guard let forming, index + 2 < rows.count else { return nil }
                let tab = tabs[row.slot]
                id = tab.id.uuidString
                let count = 2 + (rows[index + 1].mate == -1 ? 0 : 1) + (rows[index + 2].mate == -1 ? 0 : 1)
                kind = .nest(forming.nest, count: count, over: nil)
                indent = CGFloat(folders.place(of: tab)?.depth ?? 0) * Folders.indent
                childIndent = indent + Folders.indent
            default: return nil
            }
            result.append(ColumnItem(id: id, kind: kind, indent: indent, y: CGFloat(row.y), height: CGFloat(row.height)))
        }
        return result
    }

    /// A space being swiped in includes travelling tabs. Resolve every
    /// partner once, before constructing the native folder and head rows.
    static func parked(_ tabs: [Tab], row: Parked) -> [Tab.ID: PhantomColumnSide] {
        guard !row.pairs.isEmpty else { return [:] }
        let input = tabs.map { PhantomRowTab(id: PhantomID(bytes: $0.id.uuid), pin: $0.pin != nil) }
        let pairs = links(row.pairs)
        var result = [PhantomColumnSide](repeating: PhantomColumnSide(), count: tabs.count)
        phantom_column_parked(input, input.count, row.tabs.count, pairs, pairs.count, &result)
        var byID: [Tab.ID: PhantomColumnSide] = [:]
        for i in tabs.indices where result[i].pair != -1 { byID[tabs[i].id] = result[i] }
        return byID
    }
}
#endif
