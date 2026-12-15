#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// Each registration describes one occurrence of a tab in a window. A
/// row edit releases its token, even if the replacement has the same ID.
/// A tab temporarily visible in two windows can notify both without
/// holding either window or any of its other tabs alive.
@MainActor
final class PhantomRowEpoch {
    weak var owner: PhantomBrowserCore?
    let parked: Bool

    init(_ owner: PhantomBrowserCore, parked: Bool) {
        self.owner = owner
        self.parked = parked
    }
}

@MainActor
struct PhantomLinkToRow {
    weak var epoch: PhantomRowEpoch?
    let offset: Int
    let space: Int
    let slot: Int
}

extension Tab {
    fileprivate func index(in epoch: PhantomRowEpoch, offset: Int, space: Int, slot: Int) -> PhantomRecord {
        coreRows.removeAll { $0.epoch == nil }
        coreRows.append(PhantomLinkToRow(epoch: epoch, offset: offset, space: space, slot: slot))
        return coreRecord(space: space, slot: slot)
    }

    private func coreRecord(space: Int, slot: Int) -> PhantomRecord {
        PhantomRecord(id: PhantomID(bytes: id.uuid), touched: touched.timeIntervalSinceReferenceDate,
                      space: space, slot: slot, agent: Switcher.agents(self),
                      retained: pin != nil || kept, asleep: asleep, guest: guest != nil)
    }

    func updateCoreRows() {
        for link in coreRows {
            guard let epoch = link.epoch, let owner = epoch.owner else { continue }
            owner.update(coreRecord(space: link.space, slot: link.slot), offset: link.offset, in: epoch)
        }
    }
}

/// Rust owns value records. The Swift window retains the tabs and resolves
/// returned positions against the same main-actor snapshot.
@MainActor
final class PhantomBrowserCore {
    private final class Storage {
        let pointer = phantom_core_new()!
        deinit { phantom_core_free(pointer) }
    }

    private let storage = Storage()
    private var core: OpaquePointer { storage.pointer }
    private var current: PhantomRowEpoch?
    private var parked: PhantomRowEpoch?
    private var parkedCount = 0
    private var splitsDirty = true
    private var reads = 0
    private(set) var rowBuilds = 0
    private(set) var parkedBuilds = 0

    func invalidateRow() { current = nil; reads = 0 }
    func invalidateParked() { parked = nil }
    func invalidateSplits() { splitsDirty = true }

    func focus(_ id: UUID?) {
        if let id {
            var key = PhantomID(bytes: id.uuid)
            phantom_core_focus(core, &key)
        } else {
            phantom_core_focus(core, nil)
        }
    }

    fileprivate func update(_ record: PhantomRecord, offset: Int, in epoch: PhantomRowEpoch) {
        guard epoch === (epoch.parked ? parked : current) else { return }
        if !phantom_core_patch(core, epoch.parked, offset, record) {
            if epoch.parked { invalidateParked() } else { invalidateRow() }
        }
    }

    private func prepare(_ tabs: [Tab]) {
        guard current == nil else { return }
        let epoch = PhantomRowEpoch(self, parked: false)
        let records = tabs.indices.map { tabs[$0].index(in: epoch, offset: $0, space: 0, slot: $0) }
        phantom_core_replace(core, false, records, records.count)
        current = epoch
        rowBuilds += 1
    }

    private func install(_ pairs: [Pair], parked: Bool) {
        let links = pairs.map { PhantomPair(first: PhantomID(bytes: $0.first.uuid), second: PhantomID(bytes: $0.second.uuid)) }
        phantom_core_splits(core, parked, links, links.count)
    }

    private func prepareSpaces(_ browser: Browser) {
        if splitsDirty {
            install(browser.pairs, parked: false)
            splitsDirty = false
        }
        guard parked == nil else { return }
        let epoch = PhantomRowEpoch(self, parked: true)
        var rows: [PhantomRecord] = []
        for (space, home) in browser.spaces.enumerated() where home.id != browser.spaceID {
            guard let row = browser.parked[home.id] else { continue }
            for (i, tab) in row.tabs.enumerated() {
                rows.append(tab.index(in: epoch, offset: rows.count, space: space, slot: i))
            }
        }
        phantom_core_replace(core, true, rows, rows.count)
        install(browser.parked.filter { $0.key != browser.spaceID }.values.flatMap(\.pairs), parked: true)
        parkedCount = rows.count
        parked = epoch
        parkedBuilds += 1
    }

    func gather(_ row: [PhantomTreeTab], paths: [Int], tasks: [PhantomID], order: inout [Int]) -> Bool {
        phantom_core_gather(core, row, row.count, paths, paths.count, tasks, tasks.count, &order)
    }

    func near(_ row: [Tab], active: UUID?, pair: Pair?, recent: [UUID]) -> Set<UUID> {
        prepare(row)
        let visible = [active, pair?.first, pair?.second].compactMap { $0 }
        let ids = (visible + recent.prefix(2)).map { PhantomID(bytes: $0.uuid) }
        let capacity = ids.count + 2 * visible.count
        var slots = [Int](repeating: 0, count: capacity)
        let count = phantom_core_near(core, ids, visible.count, ids.count, &slots, capacity)
        guard (0...capacity).contains(count) else {
            let activity = PhantomTabPolicy.lifecycle(row, active: active, pair: pair, recent: recent)
            return Set(row.indices.compactMap { activity[$0].nearby ? row[$0].id : nil })
        }
        return Set(slots.prefix(count).map { row[$0].id })
    }

    func find(_ id: UUID, in tabs: [Tab]) -> Int? {
        // A tab burst can mutate the row after every lookup. Avoid building
        // an index just to discard it after one read.
        if current == nil && (tabs.count < 32 || reads < 3) {
            reads += 1
            return tabs.firstIndex { $0.id == id }
        }
        prepare(tabs)
        let at = phantom_core_find(core, PhantomID(bytes: id.uuid))
        return tabs.indices.contains(at) && tabs[at].id == id ? at : nil
    }

    func recent(_ browser: Browser, all: Bool, limit: Int?) -> (tabs: [Tab], homes: [UUID: Space])? {
        let row = browser.tabs
        prepare(row)
        prepareSpaces(browser)
        let available = row.count + (all ? parkedCount : 0)
        let capacity = min(available, max(0, limit ?? available))
        var hits = [PhantomHit](repeating: PhantomHit(), count: capacity)
        let used = phantom_core_recent(core, all, &hits, capacity)
        var result: [Tab] = []
        result.reserveCapacity(used)
        var homes: [UUID: Space] = [:]
        let spaces = browser.spaces
        let others = browser.parked
        for hit in hits.prefix(used) {
            let tab: Tab
            if hit.parked {
                guard spaces.indices.contains(hit.space), let other = others[spaces[hit.space].id],
                      other.tabs.indices.contains(hit.slot) else { invalidateParked(); return nil }
                tab = other.tabs[hit.slot]
                homes[tab.id] = spaces[hit.space]
            } else {
                guard row.indices.contains(hit.slot) else { invalidateRow(); return nil }
                tab = row[hit.slot]
            }
            guard tab.id == UUID(uuid: hit.id.bytes) else {
                invalidateRow()
                invalidateParked()
                return nil
            }
            result.append(tab)
        }
        return (result, homes)
    }

    func back(in tabs: [Tab], leaving: UUID, liveOnly: Bool, sealed: (Tab) -> Bool) -> Tab? {
        prepare(tabs)
        let capacity = min(8, tabs.count)
        var slots = [Int](repeating: 0, count: capacity)
        let count = phantom_core_back(core, PhantomID(bytes: leaving.uuid), liveOnly, &slots, capacity)
        for index in slots.prefix(count) where tabs.indices.contains(index) && !sealed(tabs[index]) {
            return tabs[index]
        }
        // Sealing belongs to the live agent session. Don't cache that
        // decision, even if the first several candidates are all sealed.
        guard count == capacity && count < tabs.count else { return nil }
        return PhantomTabPolicy.back(tabs.filter { $0.id != leaving && !sealed($0) }, liveOnly: liveOnly)
    }
}
#endif
