#if PHANTOM_RUST
import Foundation
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomPinsTests {
    @Test func optionalAddressesRemainDistinctAndOrderUsesTheFirstKey() {
        let rows: [[String?]] = [["Café", nil, ""], ["Cafe\u{301}", nil, "", "café"]]
        let result = SharedPins.merge(rows) { $0 }
        #expect(result.kept == ["Café", nil, "", nil, "café"])
        #expect(result.dropped == ["Cafe\u{301}", ""])
        let a = UUID(), b = UUID(), c = UUID(), d = UUID()
        let sorted = SharedPins.ordered([c, b, a, b, d, a], id: { $0 }, by: [a, b, a])
        #expect(sorted == [a, a, b, b, c, d])
    }

    @Test func keyFirstAndFollowNeverStealAnotherPagesObject() throws {
        try #require(Store.testing)
        let url = URL(string: "https://shared.test/")!
        let store = WKWebsiteDataStore.nonPersistent()
        let pages = (0..<3).map { _ -> Tab in
            let tab = Tab(later: store, factory: .webKitOnly)
            tab.restore(url: url, title: "Local")
            tab.everywhere = UUID()
            return tab
        }
        defer { pages.forEach { $0.close() } }
        func entry(_ key: UUID) -> Session.Entry {
            Session.Entry(url: url.absoluteString, title: "Incoming", pin: "p", id: key.uuidString)
        }
        let enable = PhantomPins.plan(.share, mine: pages, incoming: [entry(pages[1].id), entry(UUID())])
        #expect(enable.changes[0].reuse === pages[1])
        #expect(enable.changes[1].reuse === pages[0])
        #expect(enable.dropped.first === pages[2])
        let first = try #require(pages[0].everywhere), second = try #require(pages[1].everywhere)
        let follow = PhantomPins.plan(.follow, mine: pages, incoming: [entry(second), entry(first), entry(UUID())],
                                      front: pages[1].id, addresses: true)
        #expect(follow.changes[0].reuse === pages[1] && !follow.changes[0].restore)
        #expect(follow.changes[1].reuse === pages[0] && follow.changes[1].restore)
        #expect(follow.changes[2].reuse == nil)
        #expect(follow.dropped.count == 1 && follow.dropped.first === pages[2])
        let a = Pair(first: pages[0].id, second: pages[1].id)
        let b = Pair(first: pages[1].id, second: pages[2].id)
        let groups = PhantomPins.pairs(.partition, tabs: [pages[0], pages[1]], incoming: [a, b])
        #expect(groups.kept == [a] && groups.parked == [b])
        let replaced = PhantomPins.pairs(.follow, tabs: pages, local: [a], incoming: [b])
        #expect(replaced.kept.isEmpty)
    }
}
#endif
