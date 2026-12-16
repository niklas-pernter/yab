#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// Ctrl+Tab borrows positions from one Rust walk. Swift's copy-on-write
/// rows freeze their native owners without building another array of all
/// eligible tabs or a dictionary mapping every parked tab to its space.
@MainActor
final class PhantomSwitchWalk {
    private let handle = phantom_switch_walk_new()!
    private var deck = PhantomSwitchDeck()
    private weak var owner: PhantomBrowserCore?
    private var front: [Tab] = []
    private var spaces: [Space] = []
    private var parked: [UUID: Parked] = [:]
    private var lower = 0
    private(set) var visible: [Tab] = []
    private(set) var homes: [UUID: Space] = [:]

    deinit { phantom_switch_walk_free(handle) }

    var count: Int { deck.count }

    func open(in browser: Browser, all: Bool) {
        owner = browser.browserCore
        front = browser.tabs
        spaces = all ? browser.spaces : []
        parked = all ? browser.parked : [:]
        deck = browser.browserCore.switchWalk(handle, in: browser, all: all)
    }

    func end() {
        _ = phantom_switch_walk_page(handle, 0, 0)
        deck = PhantomSwitchDeck()
        owner = nil
        front = []
        spaces = []
        parked = [:]
        visible.removeAll(keepingCapacity: true)
        homes.removeAll(keepingCapacity: true)
    }

    private func entry(at index: Int) -> (tab: Tab, home: Space?)? {
        guard index >= 0, index < count, let hits = deck.hits else { return nil }
        let hit = hits[index]
        let tab: Tab
        let home: Space?
        if hit.parked {
            guard spaces.indices.contains(hit.space) else { return nil }
            let space = spaces[hit.space]
            guard let row = parked[space.id], row.tabs.indices.contains(hit.slot) else { return nil }
            tab = row.tabs[hit.slot]
            home = space
        } else {
            guard front.indices.contains(hit.slot) else { return nil }
            tab = front[hit.slot]
            home = nil
        }
        guard tab.id == UUID(uuid: hit.id.bytes) else { return nil }
        return (tab, home)
    }

    func leads(_ id: UUID?) -> Bool {
        guard let id, count > 0, let hits = deck.hits else { return false }
        return UUID(uuid: hits[0].id.bytes) == id
    }

    /// Diagnostics can still inspect the entire frozen order.
    var order: [Tab] { (0..<count).compactMap { entry(at: $0)?.tab } }

    func page(_ range: Range<Int>) -> Bool {
        guard phantom_switch_walk_page(handle, range.lowerBound, range.upperBound) else { return false }
        lower = range.lowerBound
        visible.removeAll(keepingCapacity: true)
        homes.removeAll(keepingCapacity: true)
        for index in range {
            guard let entry = entry(at: index) else {
                // Never shift an unrelated tab into a stale slot. Rebuild
                // the index on the next walk if the native row disagrees.
                owner?.invalidateRow()
                owner?.invalidateParked()
                visible.removeAll()
                homes.removeAll()
                break
            }
            visible.append(entry.tab)
            if let home = entry.home { homes[entry.tab.id] = home }
        }
        return true
    }

    func tile(at index: Int) -> Tab? {
        guard index >= lower else { return nil }
        let offset = index - lower
        return visible.indices.contains(offset) ? visible[offset] : nil
    }

    func drop(at index: Int) {
        deck = phantom_switch_walk_drop(handle, index)
        if count == 0 {
            visible.removeAll(keepingCapacity: true)
            homes.removeAll(keepingCapacity: true)
        }
    }

    func request(_ index: Int) -> UInt64 {
        phantom_switch_walk_request(handle, index)
    }

    func settle(_ index: Int, _ ticket: UInt64) -> Bool {
        phantom_switch_walk_settle(handle, index, ticket)
    }
}
#endif
