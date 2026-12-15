#if PHANTOM_RUST
import Foundation
import PhantomTabs
#endif

/// A tab switch held until its page has drawn (Browser.select): which tab,
/// and which attempt. Each hold is a new attempt, so a finisher left from an
/// earlier one (A→B→A→B, its 80 ms timer still due) can't end a later hold
/// early and land the window's redraw on the page's first frame (#243).
struct SwitchHold: Equatable {
    #if PHANTOM_RUST
    private var state = PhantomHold()
    var tab: Tab.ID? { state.pending ? UUID(uuid: state.id.bytes) : nil }
    var attempt: Int { state.attempt }

    mutating func hold(_ id: Tab.ID) -> Int {
        var target = PhantomID(bytes: id.uuid)
        return phantom_hold(&state, &target)
    }

    mutating func release() { _ = phantom_hold(&state, nil) }

    func holds(_ id: Tab.ID, attempt: Int) -> Bool {
        var current = state
        var target = PhantomID(bytes: id.uuid)
        return phantom_holds(&current, &target, attempt)
    }

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.tab == rhs.tab && lhs.attempt == rhs.attempt
    }
    #else
    private(set) var tab: Tab.ID?
    private(set) var attempt = 0

    mutating func hold(_ id: Tab.ID) -> Int {
        attempt &+= 1
        tab = id
        return attempt
    }

    mutating func release() { tab = nil }

    func holds(_ id: Tab.ID, attempt: Int) -> Bool { tab == id && self.attempt == attempt }
    #endif
}
