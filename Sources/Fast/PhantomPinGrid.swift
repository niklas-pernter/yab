#if PHANTOM_RUST
import Foundation
import Observation
import PhantomTabs

@MainActor
@Observable
final class PhantomPinGrid {
    var revision: UInt = 0
    var keptRevision: UInt = 0

    static func place(_ a: Tab, _ b: Tab, in browser: Browser, pin: Bool, shared: Bool, cell: Int?) -> [Tab]? {
        let row = browser.tabs, core = browser.browserCore
        guard let first = core.index(of: a, in: row), let second = core.index(of: b, in: row) else { return nil }
        // Sharing belongs to the host. Only inspect the shared prefix,
        // leaving out any homes that are about to move together.
        var sharedEnd = 0
        if pin && (shared || cell != nil) {
            for tab in row where tab !== a && tab !== b {
                guard tab.everywhere != nil else { break }
                sharedEnd += 1
            }
        }
        let request = PhantomPinPlacement(first: first, second: second, shared_end: sharedEnd,
                                          cell: cell ?? 0, has_cell: cell != nil, pin: pin,
                                          shared: shared, shows_shared: pin && browser.showsShared(browser.spaceID))
        return core.placingPins(in: row, pairs: browser.pairs, request: request)
    }

    static func copies(_ swaps: [(Tab, Tab)], in browser: Browser) -> [Tab]? {
        let row = browser.tabs, core = browser.browserCore
        var moves: [PhantomPinSwap] = []
        for (copy, home) in swaps {
            guard let from = core.index(of: copy, in: row), let to = core.index(of: home, in: row) else { return nil }
            moves.append(PhantomPinSwap(copy: from, home: to))
        }
        var order = [Int](repeating: 0, count: row.count)
        guard phantom_pin_copies(row.count, moves, moves.count, &order) else { return nil }
        return order.map { row[$0] }
    }

    static func members(of pins: [Tab], pairs: [Pair]) -> [Pair] {
        guard !pairs.isEmpty else { return [] }
        let ids = pins.compactMap { $0.pin == nil ? nil : PhantomID(bytes: $0.id.uuid) }
        let links = pairs.map { PhantomPair(first: PhantomID(bytes: $0.first.uuid), second: PhantomID(bytes: $0.second.uuid)) }
        var indices = [Int](repeating: 0, count: pairs.count)
        let n = phantom_pin_members(ids, ids.count, links, links.count, &indices)
        return indices.prefix(n).map { pairs[$0] }
    }
}
#endif
