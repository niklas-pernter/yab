#if PHANTOM_RUST
import AppKit
import Testing
@testable import Fast

@Suite(.serialized)
@MainActor
struct PhantomPageProcessesTests {
    @Test func onlyMatchingLiveSitesAndStoresCanSupplyASibling() {
        // Group zero has a mixed site. The least loaded process has the
        // wrong store. Groups two and three are tied, so two wins.
        let groups = [[0, 1], [2], [3, 4], [5, 6], [7, 8, 9], []]
        var queried: [Int] = []
        let sibling = PhantomPageProcesses.sibling(groups, limit: 6, site: { slot in
            queried.append(slot)
            return slot != 1
        }, store: { $0 != 2 })
        #expect(sibling == 3)
        #expect(queried == [2, 0, 1, 3, 4])
        let early = PhantomPageProcesses.sibling(groups, limit: 7, site: { _ in true }, store: { _ in true })
        #expect(early == nil)
        let mixed = PhantomPageProcesses.sibling([[0, 1]], limit: 1, site: { $0 == 0 }, store: { _ in true })
        #expect(mixed == nil)
    }

    @Test func workerGroupsKeepAllTheirLivePages() {
        let pages = [11, 12, 13, 14, 15, 16]
        let pids: [Int: Int32] = [11: 7, 12: 8, 14: 7, 15: 9, 16: 9]
        let workers = PhantomPageProcesses.groups(pages, workersOnly: true, pid: { pids[$0] },
                                                   worker: { $0 == 14 || $0 == 15 })
        #expect(workers.map(\.pid) == [7, 9])
        #expect(workers.map(\.pages) == [[11, 14], [15, 16]])
        let all = PhantomPageProcesses.groups(pages, pid: { pids[$0] })
        #expect(all.map(\.pages) == [[11, 14], [12], [15, 16]])
    }

    @Test func estimatesRequireKnownOwnershipAndPreserveMeasuredZero() throws {
        let first = NSView(), second = NSView(), missing = NSView(), zero = NSView()
        var samples = [
            PageProcesses.Process(pid: 1, views: [first, second], footprint: 101),
            PageProcesses.Process(pid: 2, views: [missing], footprint: nil),
            PageProcesses.Process(pid: 3, views: [zero], footprint: 0),
            PageProcesses.Process(pid: 4, views: [], footprint: 49),
        ]
        let shares = try #require(PhantomPageProcesses.shares(samples))
        #expect(shares[ObjectIdentifier(first)] == 50)
        #expect(shares[ObjectIdentifier(second)] == 50)
        #expect(shares[ObjectIdentifier(missing)] == nil)
        #expect(shares[ObjectIdentifier(zero)] == 0)
        #expect(PhantomPageProcesses.memory(samples).totals.bytes == 150)
        samples.append(PageProcesses.Process(pid: 5, views: nil, footprint: 3))
        #expect(PhantomPageProcesses.shares(samples) == nil)
        #expect(PhantomPageProcesses.shares([])?.isEmpty == true)
    }
}
#endif
