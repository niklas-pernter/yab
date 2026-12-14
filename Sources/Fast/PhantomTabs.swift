#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// A window discards this value whenever its tab row changes. The index
/// contains only IDs and offsets, so it cannot retain closed tabs.
@MainActor
struct PhantomTabLocations {
    private var slots: [PhantomLocation] = []
    private var reads = 0

    mutating func find(_ id: UUID, in row: [Tab]) -> Int? {
        if slots.isEmpty {
            // Opening a batch changes the row after almost every read.
            // Avoid sorting a large index that won't be reused.
            if row.count < 32 || reads < 3 {
                reads += 1
                return row.firstIndex { $0.id == id }
            }
            slots = row.indices.map { PhantomLocation(id: PhantomID(bytes: row[$0].id.uuid), slot: $0) }
            phantom_index(&slots, row.count)
        }
        var key = PhantomID(bytes: id.uuid)
        let index = phantom_lookup(slots, slots.count, &key)
        return row.indices.contains(index) && row[index].id == id ? index : nil
    }
}

/// The Rust functions borrow contiguous value records for one call. Tabs,
/// WebKit objects and surfaces stay on this side, owned by their window.
@MainActor
enum PhantomTabPolicy {
    static func lifecycle(_ tabs: [Tab], active: UUID?, pair: Pair?, recent: [UUID]) -> [PhantomActivity] {
        var rows = tabs.map { tab in
            PhantomActivity(visible: tab.id == active || pair?.first == tab.id || pair?.second == tab.id,
                            recent: recent.prefix(2).contains(tab.id), sleeping: tab.asleep,
                            pictured: tab.hasSleepPicture, tier: 0, nearby: false)
        }
        phantom_lifecycle(&rows, tabs.count)
        return rows
    }

    nonisolated static func inactive(slow: Bool, saving: Bool) -> UInt8 {
        phantom_inactive(slow, saving)
    }

    nonisolated static func step(from here: Int, by direction: Int, skipping: [Bool]) -> Int? {
        guard skipping.indices.contains(here) else { return nil }
        let at = phantom_step(skipping, skipping.count, here, direction)
        return skipping.indices.contains(at) ? at : nil
    }

    private static func row(_ tab: Tab, slot: Int, active: Tab.ID?) -> PhantomTab {
        PhantomTab(id: PhantomID(bytes: tab.id.uuid), touched: tab.touched.timeIntervalSinceReferenceDate,
                   slot: slot, active: tab.id == active, agent: Switcher.agents(tab),
                   retained: tab.pin != nil || tab.kept, asleep: tab.asleep)
    }

    static func order(_ tabs: [Tab], active: Tab.ID?, pairs: [Pair], limit: Int?) -> [Tab] {
        var rows = tabs.indices.map { row(tabs[$0], slot: $0, active: active) }
        let splits = pairs.map {
            PhantomPair(first: PhantomID(bytes: $0.first.uuid), second: PhantomID(bytes: $0.second.uuid))
        }
        let count = phantom_switch(&rows, tabs.count, splits, splits.count, max(0, limit ?? tabs.count))
        return rows.prefix(count).map { tabs[$0.slot] }
    }

    static func back(_ tabs: [Tab], liveOnly: Bool) -> Tab? {
        let rows = tabs.indices.map { row(tabs[$0], slot: $0, active: nil) }
        let next = phantom_back(rows, rows.count, liveOnly)
        return tabs.indices.contains(next) ? tabs[next] : nil
    }

    static func idle(_ tabs: [Tab], recent: [Tab.ID], wait: TimeInterval, now: TimeInterval) -> [Tab] {
        var rows = tabs.indices.map { index in
            let tab = tabs[index]
            return PhantomSleeper(idle: tab.idle(at: now), bytes: 0, slot: index,
                                  recent: recent.contains(tab.id) ? 1 : 0,
                                  revisited: tab.revisited, last_resort: false)
        }
        let count = phantom_idle(&rows, tabs.count, wait)
        return rows.prefix(count).map { tabs[$0.slot] }
    }

    static func relief(_ eligible: [Tab], recent: [Tab.ID], now: TimeInterval,
                       reason: (Tab) -> String?, weight: (Tab) -> UInt64) -> Tab? {
        var rows: [PhantomSleeper] = []
        var candidates: [Tab] = []
        for tab in eligible {
            let protection = reason(tab)
            guard protection == nil || Browser.lastToGo.contains(protection ?? "") else { continue }
            let rank = recent.firstIndex(of: tab.id).map { $0 + 1 } ?? 0
            rows.append(PhantomSleeper(idle: tab.idle(at: now), bytes: rank == 0 ? weight(tab) : 0,
                                       slot: candidates.count, recent: rank,
                                       revisited: tab.revisited, last_resort: protection != nil))
            candidates.append(tab)
        }
        let next = phantom_relief(rows, rows.count)
        return candidates.indices.contains(next) ? candidates[next] : nil
    }

    nonisolated static func previews(_ entries: [PageStills.Entry], budget: Int, whole: Int) -> (reduce: [UUID], drop: [UUID]) {
        var rows = entries.indices.map { index in
            let e = entries[index]
            return PhantomPreview(used: e.used, bytes: e.bytes, slot: index,
                                  reduced: e.reduced, near: e.near, showing: e.showing,
                                  halve: false, drop: false)
        }
        phantom_previews(&rows, entries.count, max(0, budget), max(0, whole))
        let reduce = rows.compactMap { $0.halve ? entries[$0.slot].owner : nil }
        let drop = rows.reversed().compactMap { $0.drop ? entries[$0.slot].owner : nil }
        return (reduce, drop)
    }
}
#endif

#if PHANTOM_RUST
/// One queue per window. A new sweep replaces the waiting list. Launch
/// only a few probes and snapshots at a time, even after a long sleep.
@MainActor
final class PhantomSleepQueue {
    struct Ticket {
        weak var tab: Tab?
        let revision: Int
        let visits: Int
        let touched: TimeInterval

        @MainActor init(_ tab: Tab) {
            self.tab = tab
            revision = tab.engineNavigationRevision
            visits = tab.visits
            touched = tab.touchedAwake
        }

        @MainActor func current(in browser: Browser) -> Tab? {
            guard let tab, !tab.gone, !tab.asleep, !tab.revisited,
                  revision == tab.engineNavigationRevision, visits == tab.visits,
                  touched == tab.touchedAwake, (tab.delegate as? Browser) === browser else { return nil }
            return tab
        }
    }

    private var waiting: ArraySlice<Ticket> = []
    private var running: [UUID: Tab] = [:]

    func stop() {
        waiting = []
        running.removeAll()
    }

    func schedule(_ tabs: [Tab], in browser: Browser) {
        waiting = tabs.filter { running[$0.id] == nil }.map { Ticket($0) }[...]
        drain(browser)
    }

    private func drain(_ browser: Browser) {
        guard !waiting.isEmpty else { return }
        let width = phantom_sleep_width(Thrift.on, Int32(clamping: Pressure.level ?? 1))
        guard width > 0, !browser.stoppedWatching, browser.prefs.sleepsTabs else {
            waiting = []
            return
        }
        while running.count < width, let ticket = waiting.popFirst() {
            guard let tab = ticket.current(in: browser), !browser.recent.prefix(Browser.keepRecent).contains(tab.id) else { continue }
            let id = tab.id
            running[id] = tab
            browser.sleep(tab, reason: .idle) { [weak self, weak browser] _ in
                // A refused probe can answer synchronously. Yield before
                // scheduling more, and let user input invalidate tickets.
                DispatchQueue.main.async {
                    guard let self, let browser else { return }
                    self.running[id] = nil
                    self.drain(browser)
                }
            }
        }
        if waiting.isEmpty { waiting = [] }
    }
}
#endif
