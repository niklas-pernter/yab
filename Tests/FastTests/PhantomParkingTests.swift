#if PHANTOM_RUST
import Foundation
import Testing
import WebKit
@testable import Fast

@Suite(.serialized)
@MainActor
struct PhantomParkingTests {
    private func tab(_ url: URL = TerminalPage.url, shared: Bool = false) -> Tab {
        let tab = Tab(later: WKWebsiteDataStore.nonPersistent(), factory: .webKitOnly)
        tab.restore(url: url, title: "Parked")
        if shared { tab.everywhere = tab.id }
        return tab
    }

    @Test func terminalSplitRetainsBothInstancesAndTheDivider() {
        let shell = tab(), partner = tab()
        defer { shell.close(); partner.close() }
        let split = Pair(first: shell.id, second: partner.id, share: 0.375)
        let plan = PhantomSpaceParking([shell, partner], pairs: [split], active: partner.id,
                                       from: Space.terminalID, to: UUID(), fromShowing: false, toShowing: false) { _ in false }
        #expect(plan.leaving.first === shell)
        #expect(plan.leaving.last === partner)
        #expect(plan.leavingPairs == [split])
        #expect(plan.remembered == partner.id)
        #expect(plan.staying.isEmpty && plan.aside.isEmpty && plan.along.isEmpty)
        #expect(!shell.gone && !partner.gone)
    }

    @Test func sharedPinsAreSeparatedBeforeAProfileBoundary() {
        let shell = tab()
        let first = tab(URL(string: "https://first.test/")!, shared: true)
        let second = tab(URL(string: "https://second.test/")!, shared: true)
        let row = [shell, first, second]
        defer { row.forEach { $0.close() } }
        let split = Pair(first: first.id, second: second.id, share: 0.6)
        for showing in [false, true] {
            var queries = 0
            let plan = PhantomSpaceParking(row, pairs: [split], active: first.id, from: UUID(), to: UUID(),
                                           fromShowing: true, toShowing: showing) { _ in
                queries += 1
                return false
            }
            #expect(queries == row.count)
            #expect(plan.leaving.count == 1 && plan.leaving.first === shell)
            #expect(plan.parkShared == !showing)
            #expect(plan.remembered == first.id)
            #expect(plan.staying.isEmpty && plan.leavingPairs.isEmpty)
            if showing {
                #expect(plan.aside.isEmpty && plan.asidePairs.isEmpty)
                #expect(plan.along.map(\.id) == [first.id, second.id])
                #expect(plan.alongPairs == [split])
            } else {
                #expect(plan.along.isEmpty && plan.alongPairs.isEmpty)
                #expect(plan.aside.map(\.id) == [first.id, second.id])
                #expect(plan.asidePairs == [split])
            }
        }
    }

    @Test func borrowedTabReturnsToItsOriginalHomeAndLeavesNoFront() {
        let guest = tab(URL(string: "https://guest.test/")!), shell = tab()
        defer { guest.close(); shell.close() }
        let home = UUID(), away = UUID(), last = UUID()
        let split = Pair(first: shell.id, second: guest.id)
        let plan = PhantomSpaceParking([shell, guest], pairs: [split], active: guest.id, from: home, to: away,
                                       fromShowing: true, toShowing: false) { $0 === guest }
        #expect(guest.homeSpace == home)
        #expect(plan.remembered == nil)
        #expect(plan.leaving.first === shell && plan.staying.first === guest)
        #expect(plan.leavingPairs.isEmpty && plan.alongPairs.isEmpty && plan.asidePairs.isEmpty)
        _ = PhantomSpaceParking([guest], pairs: [], active: nil, from: away, to: last,
                                fromShowing: false, toShowing: false) { _ in true }
        #expect(guest.homeSpace == home)
        _ = PhantomSpaceParking([guest], pairs: [], active: nil, from: last, to: home,
                                fromShowing: false, toShowing: true) { _ in true }
        #expect(guest.homeSpace == nil)
    }
}
#endif
