#if PHANTOM_RUST
import Foundation
import PhantomTabs
import WebKit

/// Transfer the original Tab, including its page, watchers and any shell.
/// The two windows retain those objects. Rust sees only eligibility flags
/// after a cheap key comparison and the slots of the affected row.
@MainActor
enum PhantomHandoff {
    enum Route: UInt8 { case deny, direct, kept, pin }
    enum Match: UInt8 { case skip, stop, kept, pin }
    enum Placement: UInt8 { case deny, append, clearBlank, replace, replaceFront }
    enum Focus: UInt8 { case background, restage, select }

    static func route(_ tab: Tab, in owner: Browser, to destination: Browser? = nil, automatic: Bool = false) -> Route {
        guard !tab.gone, owner.browserCore.index(of: tab, in: owner.tabs) != nil else { return .deny }
        if automatic, tab.builtPage != nil || tab.onCall { return .deny }
        let request = PhantomWindowMove(
            automatic: automatic, blocked: automatic ? BrowserWindows.handingOff != 0 : owner === destination,
            normal: (destination?.windowPurpose ?? (automatic ? owner.windowPurpose : .normal)) == .normal,
            same_space: destination == nil || destination?.spaceID == owner.spaceID, shared: tab.everywhere != nil,
            private_tab: tab.shy, split: owner.partner(of: tab) != nil, call: tab.onCall,
            asleep: tab.asleep, listed: owner.listed(tab), terminal: tab.holdsTerminal)
        return Route(rawValue: phantom_window_move(request)) ?? .deny
    }

    /// Find the first matching key in this window. A split at that match
    /// rules out the whole window. A different store can never donate a
    /// live page. pageStore and builtPage never construct a view.
    static func match(_ target: Tab, in owner: Browser, other: Browser, automatic: Bool) -> (Match, Tab?) {
        let key = target.everywhere ?? KeptEverywhere.key(target)
        let shared = target.everywhere != nil
        let sameSpace = owner.spaceID == other.spaceID
        guard shared || sameSpace else { return (.skip, nil) }
        for tab in other.tabs where tab !== target && !tab.gone {
            guard (tab.everywhere ?? KeptEverywhere.key(tab)) == key else { continue }
            let candidate = PhantomHandoffCandidate(
                shared: tab.everywhere != nil, same_space: sameSpace,
                same_store: automatic && tab.pageStore === target.pageStore,
                listed: other.listed(tab), call: tab.onCall, asleep: tab.asleep,
                built: tab.builtPage != nil, private_tab: tab.shy, bench: tab.bench, guest: tab.guest != nil,
                split: other.partner(of: tab) != nil, terminal: tab.holdsTerminal)
            let result = Match(rawValue: phantom_handoff_match(automatic, shared, candidate)) ?? .stop
            if result != .skip { return (result, tab) }
        }
        return (.skip, nil)
    }

    static func transfer(_ tab: Tab, from source: Browser, to destination: Browser, selecting: Bool) -> Bool {
        let route = route(tab, in: source, to: destination)
        guard route != .deny, destination.browserCore.find(tab.id, in: destination.tabs) == nil else { return false }
        if route == .kept {
            let (choice, mine) = match(tab, in: source, other: destination, automatic: false)
            guard choice != .stop else { return false }
            if let mine, KeptEverywhere.first != nil, let standIn = source.keptStandIn(for: tab) {
                source.moveOut(tab, leaving: standIn)
                destination.moveIn(tab, selecting: selecting, replacing: mine)
                return true
            }
        }
        source.moveOut(tab)
        destination.moveIn(tab, selecting: selecting)
        return true
    }

    static func handOff(_ mine: Tab, to destination: Browser, windows: @autoclosure () -> [Browser]) -> Bool {
        guard route(mine, in: destination, automatic: true) != .deny else { return false }
        for source in windows() where source !== destination && source.windowPurpose == .normal {
            let (choice, candidate) = match(mine, in: destination, other: source, automatic: true)
            guard let live = candidate else { continue }
            let standIn: Tab?
            switch choice {
            case .skip, .stop:
                continue
            case .pin:
                guard let key = mine.everywhere else { continue }
                standIn = source.sessionEntry(live, id: key).flatMap { source.madePin($0, key: key) }
            case .kept:
                standIn = source.keptStandIn(for: live)
            }
            guard let standIn else { continue }
            BrowserWindows.handingOff += 1
            defer { BrowserWindows.handingOff -= 1 }
            source.moveOut(live, leaving: standIn)
            destination.moveIn(live, selecting: false, replacing: mine)
            destination.select(live)
            return true
        }
        return false
    }

    /// Only a departing foreground tab needs a new landing in a nonempty window.
    enum Landing { case stay, field, select(Tab) }

    static func landing(_ row: [Tab], at index: Int, stand: Bool, active: Bool) -> Landing {
        let slot = row.withUnsafeBufferPointer { buffer in
            phantom_handoff_landing(buffer.count, index, stand, active, buffer.baseAddress) { context, i in
                guard let context else { return false }
                let tab = context.assumingMemoryBound(to: Tab.self)[i]
                return MainActor.assumeIsolated {
                    tab.pin == nil && !tab.kept && !Agents.shared.sealed(tab)
                }
            }
        }
        if slot == row.count { return .field }
        return row.indices.contains(slot) ? .select(row[slot]) : .stay
    }

    static func placement(_ tab: Tab, in browser: Browser, selecting: Bool, replacing mine: Tab?) -> (Placement, Int) {
        let row = browser.tabs
        guard !tab.gone, browser.browserCore.index(of: tab, in: row) == nil else { return (.deny, row.count) }
        let at = mine.flatMap { browser.browserCore.index(of: $0, in: row) } ?? row.count
        let blank = mine == nil && row.count == 1 && row[0].isBlank
        let protected: Bool
        if let mine {
            protected = mine.holdsTerminal || mine.onCall || !mine.asleep || mine.builtPage != nil
        } else {
            protected = blank && (row[0].holdsTerminal || row[0].onCall)
        }
        let request = PhantomWindowArrival(
            count: row.count, replacement: at, normal: browser.windowPurpose == .normal,
            private_tab: tab.shy, selecting: selecting, replacing: mine != nil,
            front: mine != nil && browser.activeID == mine?.id, blank: blank, protected_tab: protected)
        return (Placement(rawValue: phantom_window_arrival(request)) ?? .deny, at)
    }

    static func focus(_ tab: Tab, in browser: Browser, selecting: Bool) -> Focus {
        let action = phantom_window_focus(selecting, !selecting && browser.active != nil, browser.activeID == tab.id)
        return Focus(rawValue: action) ?? .background
    }
}
#endif
