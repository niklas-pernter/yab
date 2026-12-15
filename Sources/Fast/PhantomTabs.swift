#if PHANTOM_RUST
import Foundation
import PhantomTabs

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
            rows.append(PhantomSleeper(idle: tab.idle(at: now), bytes: 0,
                                       slot: candidates.count, recent: rank,
                                       revisited: tab.revisited, last_resort: protection != nil))
            candidates.append(tab)
        }
        let count = phantom_contenders(&rows, candidates.count)
        guard count > 0 else { return nil }
        if count == 1 { return candidates[rows[0].slot] }
        for i in 0..<count { rows[i].bytes = weight(candidates[rows[i].slot]) }
        let next = phantom_relief(rows, count)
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

    // Swift owns only references and the document identity captured when
    // enqueued. Rust owns queue order, exclusivity and attempt lifetimes.
    private var tickets: [Ticket] = []
    private var held: [UInt64: Tab] = [:]

    func stop(in browser: Browser) {
        browser.browserCore.cancelProbes()
        tickets = []
        held.removeAll()
    }

    func schedule(_ tabs: [Tab], in browser: Browser) {
        tickets = browser.browserCore.enqueueProbes(tabs) ? tabs.map { Ticket($0) } : []
        drain(browser)
    }

    private func drain(_ browser: Browser) {
        guard !tickets.isEmpty else { return }
        let core = browser.browserCore
        let width = phantom_sleep_width(Thrift.on, Int32(clamping: Pressure.level ?? 1))
        guard width > 0, !browser.stoppedWatching, browser.prefs.sleepsTabs else {
            _ = core.takeProbe(width: 0)
            tickets = []
            return
        }
        let recent = browser.recentlyUsed()
        while !tickets.isEmpty {
            let probe = core.takeProbe(width: width)
            guard probe.token != 0 else { return }
            let ticket = tickets[probe.slot]
            if !probe.pending { tickets = [] }
            guard let tab = ticket.current(in: browser), !recent.contains(tab.id) else {
                core.finishProbe(probe.token)
                continue
            }
            let token = probe.token
            held[token] = tab
            browser.sleep(tab, reason: .idle) { [weak self, weak browser] _ in
                // A refusal can be synchronous. Yield before filling the
                // next slot so a visit or navigation can cancel the ticket.
                DispatchQueue.main.async {
                    guard let self, let browser, browser.browserCore.finishProbe(token) else { return }
                    self.held[token] = nil
                    self.drain(browser)
                }
            }
        }
    }
}
#endif
