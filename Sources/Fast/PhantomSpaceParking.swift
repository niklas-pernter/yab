#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// Route references from the original row. A parked tab still owns the
/// exact same WebKit page, playing media, or terminal and shell.
@MainActor
struct PhantomSpaceParking {
    static func turn(_ order: [Space], from: UUID, to: UUID, carryingFrom home: UUID?) -> PhantomSpaceTurn {
        let pages = order.map { PhantomID(bytes: $0.id.uuid) }
        let route = PhantomPair(first: PhantomID(bytes: from.uuid), second: PhantomID(bytes: to.uuid))
        return phantom_space_turn(pages, pages.count, route, home != nil, home == to, to == Space.mailID)
    }

    var leaving: [Tab] = []
    var staying: [Tab] = []
    var along: [Tab] = []
    var aside: [Tab] = []
    var leavingPairs: [Pair] = []
    var alongPairs: [Pair] = []
    var asidePairs: [Pair] = []
    let remembered: UUID?
    let parkShared: Bool

    init(_ tabs: [Tab], pairs: [Pair], active: UUID?, from: UUID, to: UUID,
         fromShowing: Bool, toShowing: Bool, travels: (Tab) -> Bool) {
        var row = tabs.map { tab in
            PhantomParkingTab(id: PhantomID(bytes: tab.id.uuid), traveling: travels(tab), bench: tab.bench,
                              shared: tab.everywhere != nil, active: tab.id == active,
                              has_home: tab.homeSpace != nil, returning: tab.homeSpace == to, route: 0, home: 0)
        }
        var splits = pairs.map {
            let pair = PhantomPair(first: PhantomID(bytes: $0.first.uuid), second: PhantomID(bytes: $0.second.uuid))
            return PhantomParkingPair(pair: pair, routes: 0)
        }
        let plan = phantom_park_space(&row, tabs.count, &splits, pairs.count, fromShowing, toShowing)
        remembered = plan.remember ? active : nil
        parkShared = plan.park_shared

        // The usual case without shared pins or working agents parks the
        // original array and never copies its tab references.
        if plan.local == tabs.count {
            leaving = tabs
        } else {
            leaving.reserveCapacity(plan.local)
            for i in row.indices {
                let tab = tabs[i]
                switch row[i].route {
                case 1: leaving.append(tab)
                case 2: aside.append(tab)
                case 4: along.append(tab)
                case 8:
                    staying.append(tab)
                    if row[i].home == 1 { tab.homeSpace = from }
                    if row[i].home == 2 { tab.homeSpace = nil }
                default: preconditionFailure("Unknown space route")
                }
            }
        }
        for i in splits.indices {
            let routes = splits[i].routes
            if routes & 1 != 0 { leavingPairs.append(pairs[i]) }
            if routes & 2 != 0 { asidePairs.append(pairs[i]) }
            if routes & 4 != 0 { alongPairs.append(pairs[i]) }
        }
    }
}
#endif
