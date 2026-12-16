#if PHANTOM_RUST
import Foundation
import Observation
import PhantomTabs

@MainActor @Observable
private final class PhantomActivityRevision {
    var revision: UInt = 0
}

/// Each registration describes one occurrence of a tab in a window. A
/// removal detaches it, even if the replacement has the same saved ID.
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
                      retained: pin != nil || kept, asleep: asleep, guest: guest != nil,
                      parent: PhantomID(bytes: (linkedFrom ?? id).uuid), linked: linkedFrom != nil,
                      pin: pin != nil, kept: kept, revisited: revisited, has_opener: opener != nil,
                      shared: everywhere != nil, shell: terminalSession != nil,
                      opener: PhantomID(bytes: (opener ?? id).uuid), awake: touchedAwake,
                      page: builtPage.map { UInt(bitPattern: ObjectIdentifier($0)) } ?? 0)
    }

    func updateCoreRows(pinChanged: Bool = false, keptChanged: Bool = false, activityChanged: Bool = false) {
        for link in coreRows {
            guard let epoch = link.epoch, let owner = epoch.owner else { continue }
            owner.update(coreRecord(space: link.space, slot: link.slot), offset: link.offset, in: epoch, pinChanged: pinChanged,
                         keptChanged: keptChanged, activityChanged: activityChanged)
        }
    }

    /// A visit changes just the two clocks. Reuse the registered occurrence
    /// in each window without reading its page, folder or agent state.
    func touchCoreRows(at when: Date, awake: Double) {
        guard !coreRows.isEmpty else { return }
        let key = PhantomID(bytes: id.uuid)
        let touched = when.timeIntervalSinceReferenceDate
        for link in coreRows {
            guard let epoch = link.epoch, let owner = epoch.owner else { continue }
            owner.touch(key, touched: touched, awake: awake, offset: link.offset,
                        space: link.space, slot: link.slot, in: epoch)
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
    private var extraRows: Set<UUID> = []
    private var sleepOrder: [Int]?
    private var splitsDirty = true
    private var parkedSplitsDirty = true
    private let pinGrid = PhantomPinGrid()
    private let activity = PhantomActivityRevision()
    private var reads = 0
    private var parkedReads = 0
    private(set) var rowBuilds = 0
    private(set) var rowEdits = 0
    private(set) var parkedBuilds = 0

    func invalidateRow() {
        reads = 0
        guard current != nil else { return }
        current = nil
        // A stale callback can retire a registration without publishing a
        // new tabs array. Rebind observers to the live row in that case.
        pinGrid.revision &+= 1
        pinGrid.keptRevision &+= 1
        activity.revision &+= 1
    }

    /// A contiguous edit or a permutation can reuse the current registrations.
    /// Only an actual tab object can carry its registration across the edit.
    func changed(from old: [Tab], to next: [Tab]) {
        guard let epoch = current else { invalidateRow(); return }
        let common = min(old.count, next.count)
        var start = 0
        while start < common, old[start] === next[start] { start += 1 }
        if old.count == next.count {
            guard start != common else { return }
            var end = common
            while end > start && old[end - 1] === next[end - 1] { end -= 1 }
            // A single different object is always a replacement. A larger
            // slice can contain a move, a pin pair or a folder shuffle.
            guard end - start > 1,
                  next[start].coreRows.contains(where: { $0.epoch === epoch }) else {
                invalidateRow()
                return
            }
            let moves = (start..<end).map { i in
                PhantomRowMove(id: PhantomID(bytes: next[i].id.uuid),
                               outgoing: UInt(bitPattern: ObjectIdentifier(old[i])),
                               incoming: UInt(bitPattern: ObjectIdentifier(next[i])))
            }
            guard phantom_core_reorder(core, common, start, moves, moves.count) else {
                invalidateRow()
                return
            }
            rowEdits += 1
            return
        }
        let removed = max(0, old.count - next.count)
        let inserted = max(0, next.count - old.count)
        for i in start..<common where old[i + removed] !== next[i + inserted] {
            invalidateRow()
            return
        }
        let added = (start..<(start + inserted)).map { next[$0].index(in: epoch, offset: $0, space: 0, slot: $0) }
        guard phantom_core_splice(core, old.count, start, removed, added, added.count) else {
            invalidateRow()
            return
        }
        for i in start..<(start + removed) { old[i].coreRows.removeAll { $0.epoch === epoch } }
        rowEdits += 1
    }

    func invalidateParked() {
        parked = nil
        parkedReads = 0
        parkedSplitsDirty = true
    }
    func invalidateSplits() { splitsDirty = true }

    enum RowCount { case pins, kept, aboveLine }

    func count(_ part: RowCount, in tabs: [Tab]) -> Int? {
        guard indexed(tabs) else { return nil }
        let counts = phantom_core_counts(core)
        switch part {
        case .pins:
            _ = pinGrid.revision
            return counts.pins
        case .kept:
            _ = pinGrid.keptRevision
            return counts.kept
        case .aboveLine:
            _ = pinGrid.revision
            _ = pinGrid.keptRevision
            return counts.pins + counts.kept
        }
    }

    /// The divider transition reads both sides of an edit. Never build
    /// a fresh index for a row the window is about to discard.
    var showsLine: Bool? {
        guard current != nil else { return nil }
        return phantom_core_counts(core).loose != 0
    }

    func focus(_ id: UUID?) {
        if let id {
            var key = PhantomID(bytes: id.uuid)
            phantom_core_focus(core, &key)
        } else {
            phantom_core_focus(core, nil)
        }
    }

    fileprivate func update(_ record: PhantomRecord, offset: Int, in epoch: PhantomRowEpoch, pinChanged: Bool,
                            keptChanged: Bool, activityChanged: Bool) {
        guard epoch === (epoch.parked ? parked : current) else { return }
        if !phantom_core_patch(core, epoch.parked, offset, record) {
            if epoch.parked { invalidateParked() } else { invalidateRow() }
        }
        if activityChanged { activity.revision &+= 1 }
        if pinChanged && !epoch.parked { pinGrid.revision &+= 1 }
        if keptChanged && !epoch.parked { pinGrid.keptRevision &+= 1 }
    }

    fileprivate func touch(_ id: PhantomID, touched: Double, awake: Double, offset: Int,
                           space: Int, slot: Int, in epoch: PhantomRowEpoch) {
        guard epoch === (epoch.parked ? parked : current) else { return }
        if !phantom_core_touch(core, epoch.parked, offset, space, slot, id, touched, awake) {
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

    /// Read just the shared pins for a workspace switch or session write.
    /// An infrequently read cold row still uses the direct Swift scan.
    func sharedPins(in tabs: [Tab]) -> [Tab]? {
        guard indexed(tabs) else { return nil }
        _ = pinGrid.revision
        var count = 0
        let base = phantom_core_shared(core, &count)
        guard (0...tabs.count).contains(count) else { return nil }
        var pins: [Tab] = []
        pins.reserveCapacity(count)
        for slot in UnsafeBufferPointer(start: base, count: count) {
            guard tabs.indices.contains(slot), tabs[slot].everywhere != nil else {
                invalidateRow()
                return nil
            }
            pins.append(tabs[slot])
        }
        return pins
    }

    private func activityHits(parked: Bool, shells: Bool) -> [PhantomHit] {
        _ = activity.revision
        let count = phantom_core_activity(core, parked, shells, nil, 0)
        guard count > 0 else { return [] }
        var hits = [PhantomHit](repeating: PhantomHit(), count: count)
        _ = phantom_core_activity(core, parked, shells, &hits, count)
        return hits
    }

    /// Never retain a shell. Recheck its owner in the native row and let
    /// the caller read the current address, status and permissions.
    func activityTabs(in browser: Browser, shells: Bool) -> [Tab]? {
        let front = browser.tabs
        guard indexed(front) else { return nil }
        var matches: [Tab] = []
        for hit in activityHits(parked: false, shells: shells) {
            guard front.indices.contains(hit.slot), front[hit.slot].id == UUID(uuid: hit.id.bytes) else {
                invalidateRow()
                return nil
            }
            matches.append(front[hit.slot])
        }
        guard shells, !browser.parked.isEmpty else { return matches }
        prepareSpaces(browser)
        let away = activityHits(parked: true, shells: true)
        if away.isEmpty && extraRows.isEmpty { return matches }
        // The panel's tie order follows the parked dictionary. Preserve
        // that order even while shared pins or Mail have a transient row
        // outside the ordinary spaces index.
        let spaces = browser.spaces
        var spans: [UUID: Range<Int>] = [:]
        var start = 0
        while start < away.count {
            let space = away[start].space
            guard spaces.indices.contains(space) else { return nil }
            var end = start + 1
            while end < away.count && away[end].space == space { end += 1 }
            spans[spaces[space].id] = start..<end
            start = end
        }
        for (id, row) in browser.parked {
            if let span = spans[id] {
                for hit in away[span] {
                    guard row.tabs.indices.contains(hit.slot), row.tabs[hit.slot].id == UUID(uuid: hit.id.bytes) else {
                        invalidateParked()
                        return nil
                    }
                    matches.append(row.tabs[hit.slot])
                }
            } else if extraRows.contains(id) {
                for tab in row.tabs where tab.terminalSession != nil { matches.append(tab) }
            }
        }
        return matches
    }

    private func install(_ pairs: [Pair], parked: Bool) {
        let links = pairs.map { PhantomPair(first: PhantomID(bytes: $0.first.uuid), second: PhantomID(bytes: $0.second.uuid)) }
        phantom_core_splits(core, parked, links, links.count)
    }

    private func prepareSplits(_ pairs: [Pair]) {
        if splitsDirty {
            install(pairs, parked: false)
            splitsDirty = false
        }
    }

    private func prepareGrid(in tabs: [Tab], pairs: [Pair]) {
        prepare(tabs)
        prepareSplits(pairs)
        // Warm hits still subscribe SwiftUI to individual pin changes.
        _ = pinGrid.revision
    }

    func gridPins(in tabs: [Tab], pairs: [Pair]) -> [Tab]? {
        prepareGrid(in: tabs, pairs: pairs)
        let count = phantom_core_pin_grid(core, nil, 0)
        guard (0...tabs.count).contains(count) else { return nil }
        if count == 0 { return [] }
        var slots = [Int](repeating: 0, count: count)
        guard phantom_core_pin_grid(core, &slots, count) == count,
              slots.allSatisfy({ tabs.indices.contains($0) && tabs[$0].pin != nil }) else {
            invalidateRow()
            return nil
        }
        return slots.map { tabs[$0] }
    }

    func pinCellCount(in tabs: [Tab], pairs: [Pair]) -> Int {
        prepareGrid(in: tabs, pairs: pairs)
        return phantom_core_pin_grid(core, nil, 0)
    }

    func pinTarget(in tabs: [Tab], pairs: [Pair], cell: Int, from: Int) -> Int {
        prepareGrid(in: tabs, pairs: pairs)
        return phantom_core_pin_target(core, cell, from)
    }

    func placingPins(in tabs: [Tab], pairs: [Pair], request: PhantomPinPlacement) -> [Tab]? {
        prepareGrid(in: tabs, pairs: pairs)
        var order = [Int](repeating: 0, count: tabs.count)
        guard phantom_pin_place(core, tabs.count, request, &order) else { return nil }
        return order.map { tabs[$0] }
    }

    /// Split membership can span the current and parked snapshots during
    /// a transfer. A local walk needs those links without indexing every
    /// tab in all the parked spaces.
    private func prepareWalk(_ browser: Browser, all: Bool) {
        prepare(browser.tabs)
        if all { prepareSpaces(browser) } else { prepareWindowSplits(browser) }
    }

    private func prepareWindowSplits(_ browser: Browser) {
        prepareSplits(browser.pairs)
        guard parkedSplitsDirty else { return }
        var links: [Pair] = []
        for (id, row) in browser.parked where id != browser.spaceID && !row.pairs.isEmpty {
            links.append(contentsOf: row.pairs)
        }
        install(links, parked: true)
        parkedSplitsDirty = false
    }

    private func prepareSpaces(_ browser: Browser) {
        prepareWindowSplits(browser)
        guard parked == nil else { return }
        let epoch = PhantomRowEpoch(self, parked: true)
        var rows: [PhantomRecord] = []
        for (space, home) in browser.spaces.enumerated() where home.id != browser.spaceID {
            guard let row = browser.parked[home.id] else { continue }
            for (i, tab) in row.tabs.enumerated() {
                rows.append(tab.index(in: epoch, offset: rows.count, space: space, slot: i))
            }
        }
        let listed = Set(browser.spaces.lazy.map(\.id).filter { $0 != browser.spaceID })
        let extra = browser.parked.filter { !listed.contains($0.key) }
        extraRows = Set(extra.keys)
        let unlisted = extra.values.flatMap { row in
            row.tabs.map { PhantomID(bytes: $0.id.uuid) }
        }
        phantom_core_unlisted(core, unlisted, unlisted.count)
        phantom_core_replace(core, true, rows, rows.count)
        // The switcher uses space order. Sleep breaks ties in parked.values
        // order. During a space transfer the dictionary can also hold a
        // transient row with no space. Use a full snapshot until it settles.
        let ranks = Dictionary(uniqueKeysWithValues: browser.parked.keys.enumerated().map { ($1, $0) })
        let order = browser.spaces.map { ranks[$0.id] ?? -1 }
        let indexed = order.filter { $0 >= 0 }
        sleepOrder = unlisted.isEmpty && indexed.count == Set(indexed).count ? order : nil
        parkedCount = rows.count
        parked = epoch
        parkedBuilds += 1
    }

    /// Both rows use the same main-actor snapshot as the index. A nil
    /// result requests the transient-space fallback. Empty means none due.
    func due(in browser: Browser, now: Double, wait: Double, pressure: Bool, excluding ids: [UUID]) -> [Tab]? {
        let row = browser.tabs
        prepare(row)
        prepareSpaces(browser)
        guard let order = sleepOrder else { return nil }
        let excluded = ids.map { PhantomID(bytes: $0.uuid) }
        let available = row.count + parkedCount
        var capacity = min(available, 16)
        while capacity > 0 {
            var hits = [PhantomHit](repeating: PhantomHit(), count: capacity)
            let count = phantom_core_due(core, now, wait, pressure, excluded, excluded.count,
                                         order, order.count, &hits, capacity)
            guard (0...available).contains(count) else { return nil }
            if count > capacity { capacity = count; continue }
            if count == 0 { return [] }
            var result: [Tab] = []
            result.reserveCapacity(count)
            let spaces = browser.spaces, parked = browser.parked
            for hit in hits.prefix(count) {
                let source: [Tab]
                if hit.parked {
                    guard spaces.indices.contains(hit.space), let home = parked[spaces[hit.space].id] else {
                        invalidateParked()
                        return nil
                    }
                    source = home.tabs
                } else {
                    source = row
                }
                guard source.indices.contains(hit.slot), source[hit.slot].id == UUID(uuid: hit.id.bytes) else {
                    invalidateRow()
                    invalidateParked()
                    return nil
                }
                result.append(source[hit.slot])
            }
            return result
        }
        return []
    }

    func waitingChild(of id: UUID, in tabs: [Tab], matches: (Tab) -> Bool) -> Bool {
        guard current != nil else { return tabs.contains(where: matches) }
        let key = PhantomID(bytes: id.uuid)
        var start = 0
        while start < tabs.count {
            let index = phantom_core_child(core, key, start)
            if index == -1 { return false }
            guard index >= start, tabs.indices.contains(index), tabs[index].opener == id else {
                invalidateRow()
                return tabs.contains(where: matches)
            }
            if matches(tabs[index]) { return true }
            start = index + 1
        }
        return false
    }

    func enqueueProbes(_ tabs: [Tab]) -> Bool {
        let ids = tabs.map { PhantomID(bytes: $0.id.uuid) }
        return phantom_core_enqueue(core, ids, ids.count)
    }

    func takeProbe(width: Int) -> PhantomProbe { phantom_core_take(core, width) }
    @discardableResult func finishProbe(_ token: UInt64) -> Bool { phantom_core_complete(core, token) }
    func cancelProbes() { phantom_core_cancel(core) }

    func noteLeft(_ id: UUID) {
        var key = PhantomID(bytes: id.uuid)
        phantom_core_left(core, &key, Browser.keepRecent * 3)
    }

    var left: [UUID] {
        get { history(openOnly: false, capacity: Browser.keepRecent * 3) }
        set {
            phantom_core_left(core, nil, 0)
            for id in newValue.reversed() { noteLeft(id) }
        }
    }

    func protected(in browser: Browser) -> [UUID] {
        prepare(browser.tabs)
        prepareSpaces(browser)
        return history(openOnly: true, capacity: Browser.keepRecent)
    }

    private func history(openOnly: Bool, capacity: Int) -> [UUID] {
        var ids = [PhantomID](repeating: PhantomID(), count: capacity)
        let count = phantom_core_history(core, openOnly, &ids, capacity)
        return ids.prefix(count).map { UUID(uuid: $0.bytes) }
    }

    func gather(_ row: [PhantomTreeTab], paths: [Int], tasks: [PhantomID], order: inout [Int]) -> Bool {
        phantom_core_gather(core, row, row.count, paths, paths.count, tasks, tasks.count, &order)
    }

    func near(_ row: [Tab], active: UUID?, pair: Pair?) -> Set<UUID> {
        prepare(row)
        // Only the visible IDs cross the bridge. Rust reads the two most
        // recent entries in place, including any that have since closed.
        return withUnsafeTemporaryAllocation(of: PhantomID.self, capacity: 3) { ids in
            var visible = 0
            func add(_ id: UUID) {
                ids[visible] = PhantomID(bytes: id.uuid)
                visible += 1
            }
            if let active { add(active) }
            if let pair {
                if pair.first != active { add(pair.first) }
                if pair.second != active && pair.second != pair.first { add(pair.second) }
            }
            return withUnsafeTemporaryAllocation(of: Int.self, capacity: visible * 3 + 2) { slots in
                slots.initialize(repeating: 0)
                let count = phantom_core_near(core, ids.baseAddress, visible, slots.baseAddress, slots.count)
                guard (0...slots.count).contains(count) else {
                    let activity = PhantomTabPolicy.lifecycle(row, active: active, pair: pair, recent: left)
                    return Set(row.indices.compactMap { activity[$0].nearby ? row[$0].id : nil })
                }
                var owners = Set<UUID>(minimumCapacity: count)
                for slot in slots.prefix(count) { owners.insert(row[slot].id) }
                return owners
            }
        }
    }

    func index(of tab: Tab, in tabs: [Tab]) -> Int? {
        if let slot = find(tab.id, in: tabs) {
            if tabs[slot] === tab { return slot }
            return tabs.firstIndex { $0 === tab }
        }
        return nil
    }

    func place(in tabs: [Tab], source: Int? = nil, paired: Bool = false, atEnd: Bool = false) -> Int {
        prepare(tabs)
        return phantom_core_place(core, source ?? tabs.count, paired, atEnd)
    }

    private func indexed(_ tabs: [Tab]) -> Bool {
        // A tab burst can mutate the row after every lookup. Avoid building
        // an index just to discard it after one read.
        if current == nil && (tabs.count < 32 || reads < 3) {
            if reads < 3 { reads += 1 }
            return false
        }
        prepare(tabs)
        return true
    }

    func find(_ id: UUID, in tabs: [Tab]) -> Int? {
        guard indexed(tabs) else { return tabs.firstIndex { $0.id == id } }
        let at = phantom_core_find(core, PhantomID(bytes: id.uuid))
        return tabs.indices.contains(at) && tabs[at].id == id ? at : nil
    }

    func removalSlot(_ id: UUID, in tabs: [Tab]) -> Int? {
        guard current != nil else { return nil }
        let at = phantom_core_remove_slot(core, PhantomID(bytes: id.uuid), tabs.count)
        return tabs.indices.contains(at) && tabs[at].id == id ? at : nil
    }

    func owner(of page: AnyObject, in tabs: [Tab]) -> Tab? {
        if indexed(tabs) {
            let hit = phantom_core_page(core, false, UInt(bitPattern: ObjectIdentifier(page)))
            if !hit.ambiguous {
                guard hit.found else { return nil }
                if tabs.indices.contains(hit.slot), tabs[hit.slot].builtPage === page { return tabs[hit.slot] }
            }
        }
        return tabs.first { $0.builtPage === page }
    }

    func parkedHit(in browser: Browser, for target: Browser.ParkedTarget) -> PhantomOwnerSlot? {
        if parked == nil && parkedReads < 3 {
            parkedReads += 1
            return nil
        }
        prepareSpaces(browser)
        switch target {
        case .page(let page):
            return phantom_core_page(core, true, UInt(bitPattern: ObjectIdentifier(page)))
        case .id(let id):
            return phantom_core_parked(core, PhantomID(bytes: id.uuid))
        case .tab(let tab):
            return phantom_core_parked(core, PhantomID(bytes: tab.id.uuid))
        }
    }

    /// Return a replacement only when a gathered ID actually left the row.
    func reconcile(_ gathered: Set<UUID>, in tabs: [Tab]) -> Set<UUID>? {
        if tabs.isEmpty { return [] }
        prepare(tabs)
        let ids = gathered.map { PhantomID(bytes: $0.uuid) }
        var slots = [Int](repeating: 0, count: ids.count)
        let count = phantom_core_picks(core, ids, ids.count, false, &slots, ids.count)
        guard count < ids.count else { return nil }
        return Set(slots.prefix(count).map { tabs[$0].id })
    }

    func chosen(_ gathered: Set<UUID>, in tabs: [Tab], active: UUID?) -> [Tab] {
        guard !tabs.isEmpty, active != nil || !gathered.isEmpty else { return [] }
        prepare(tabs)
        let ids = gathered.map { PhantomID(bytes: $0.uuid) }
        var capacity = min(tabs.count, ids.count + 1)
        var slots = [Int](repeating: 0, count: capacity)
        let count = phantom_core_picks(core, ids, ids.count, true, &slots, capacity)
        if count > capacity {
            // A tab replacement can briefly have two copies of one saved ID.
            capacity = count
            slots = [Int](repeating: 0, count: capacity)
            _ = phantom_core_picks(core, ids, ids.count, true, &slots, capacity)
        }
        return slots.prefix(count).map { tabs[$0] }
    }

    func chosenCount(_ gathered: Set<UUID>, in tabs: [Tab]) -> Int {
        prepare(tabs)
        let ids = gathered.map { PhantomID(bytes: $0.uuid) }
        return phantom_core_picks(core, ids, ids.count, true, nil, 0)
    }

    /// A missing endpoint means Select All. A stale shift-click must leave
    /// the prior selection alone. Agent visibility stays a live check.
    func selection(in tabs: [Tab], through endpoint: UUID? = nil) -> Set<UUID>? {
        prepare(tabs)
        let range: PhantomSelection
        if let endpoint {
            var key = PhantomID(bytes: endpoint.uuid)
            range = phantom_core_range(core, &key)
        } else {
            range = phantom_core_range(core, nil)
        }
        guard range.count > 0 else { return nil }
        let agents = Agents.shared
        return Set(tabs[range.first..<(range.first + range.count)].lazy.filter { !agents.sealed($0) }.map(\.id))
    }

    /// Split membership is needed only for a side close. Close Others
    /// deliberately includes retained tabs, which are put down by close.
    func closeTargets(_ group: [Tab], in tabs: [Tab], pairs: [Pair] = [], before: Bool? = nil) -> [Tab] {
        guard !group.isEmpty, !tabs.isEmpty else { return [] }
        prepare(tabs)
        if before != nil { prepareSplits(pairs) }
        let selected = group.map { PhantomID(bytes: $0.id.uuid) }
        var slots = [Int](repeating: 0, count: tabs.count)
        let side: Int8 = before.map { $0 ? -1 : 1 } ?? 0
        let plan = phantom_core_bulk(core, selected, selected.count, side, &slots, tabs.count)
        guard plan.count > 0 else { return [] }
        let agents = Agents.shared
        if before != nil, agents.sealed(tabs[plan.first]) { return [] }
        return slots.prefix(plan.count).compactMap { slot in
            let tab = tabs[slot]
            return tab.onCall || agents.sealed(tab) ? nil : tab
        }
    }

    func switchWalk(_ walk: OpaquePointer, in browser: Browser, all: Bool) -> PhantomSwitchDeck {
        let row = browser.tabs
        prepareWalk(browser, all: all)
        return phantom_switch_walk_open(walk, core, all, row.count + (all ? parkedCount : 0))
    }

    func recent(_ browser: Browser, all: Bool, limit: Int?) -> (tabs: [Tab], homes: [UUID: Space])? {
        let row = browser.tabs
        prepareWalk(browser, all: all)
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

    func afterClose(in tabs: [Tab], leaving: Tab, consecutive: Bool, mail: Bool, sealed: (Tab) -> Bool) -> Tab? {
        prepare(tabs)
        let key = PhantomID(bytes: leaving.id.uuid)
        var parent = PhantomID(bytes: (leaving.from ?? leaving.id).uuid)
        var capacity = min(8, tabs.count)
        while capacity > 0 {
            var slots = [Int](repeating: 0, count: capacity)
            let used = phantom_core_after_close(core, key, &parent, consecutive, mail, &slots, capacity)
            for index in slots.prefix(used) where !sealed(tabs[index]) { return tabs[index] }
            guard used == capacity, capacity < tabs.count else { break }
            capacity = tabs.count
        }
        return nil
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
