#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// The browser index supplies due pages. Rust asks for the live activity
/// checks that can still affect this sweep. No result survives a yield.
@MainActor
enum PhantomIdleSweep {
    private enum Mode: UInt8 { case idle, split, pressure }

    private static func plan(_ tabs: [Tab], mode: Mode, recent: [UUID], refused: Set<UUID>, now: Double,
                             reason: (Tab) -> String?) -> (rows: [PhantomSleeper], count: Int, local: Int) {
        guard !tabs.isEmpty else { return ([], 0, 0) }
        let used = recent.map { PhantomID(bytes: $0.uuid) }
        var pages = tabs.map { tab in
            let kept = tab.kept
            return PhantomSweepPage(id: PhantomID(bytes: tab.id.uuid), idle: mode == .pressure ? tab.idle(at: now) : 0,
                                    status: 0, revisited: tab.revisited, bench: tab.bench, pin: tab.pin != nil,
                                    kept: kept, placed: kept && tab.placedByFolder, shell: tab.holdsTerminal,
                                    refused: !refused.isEmpty && refused.contains(tab.id), chromium: false)
        }
        var rows = [PhantomSleeper](repeating: PhantomSleeper(), count: pages.count)
        while true {
            let next = phantom_idle_sweep(pages, pages.count, used, used.count, mode.rawValue, &rows)
            guard next.probe else { return (rows, next.count, next.local) }
            for i in 0..<next.count {
                let slot = rows[i].slot
                let tab = tabs[slot]
                if let protection = reason(tab) {
                    pages[slot].status = Browser.lastToGo.contains(protection) ? 2 : 3
                } else {
                    pages[slot].status = 1
                    if mode == .split { pages[slot].chromium = tab.builtPage?.engine == .chromium }
                }
            }
        }
    }

    static func relief(_ tabs: [Tab], recent: [UUID], refused: Set<UUID>, now: Double,
                       reason: (Tab) -> String?, weight: (Tab) -> UInt64) -> Tab? {
        var result = plan(tabs, mode: .pressure, recent: recent, refused: refused, now: now, reason: reason)
        guard result.count > 0 else { return nil }
        if result.count == 1 { return tabs[result.rows[0].slot] }
        for i in 0..<result.count {
            let slot = result.rows[i].slot
            result.rows[i].bytes = weight(tabs[slot])
        }
        let winner = phantom_relief(result.rows, result.count)
        return tabs.indices.contains(winner) ? tabs[winner] : nil
    }

    static func idle(_ tabs: [Tab], split: Bool, reason: (Tab) -> String?) -> (local: [Tab], chromium: [Tab]) {
        let result = plan(tabs, mode: split ? .split : .idle, recent: [], refused: [], now: 0, reason: reason)
        let local = result.rows.prefix(result.local).map { tabs[$0.slot] }
        let chromium = result.rows[result.local..<result.count].map { tabs[$0.slot] }
        return (local, chromium)
    }
}
#endif
