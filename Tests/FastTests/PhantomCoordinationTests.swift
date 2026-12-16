#if PHANTOM_RUST
import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomCoordinationTests {
    private typealias Event = PhantomExtensions.Event
    private struct Row {
        let key: UUID
        let tabs: [UUID]
        var link = false
    }

    /// The pre-migration placement algorithm, operating on already eligible
    /// IDs. It used the Rust survivor calculation independently per window.
    private struct Reference {
        var placed: [UUID: [UUID]] = [:]
        var home: [UUID: UUID] = [:]

        mutating func place(_ rows: [Row], verifySlots: Bool = true) -> [Event] {
            var claimed = Set<UUID>()
            var now: [UUID: [UUID]] = [:]
            var slots: [UUID: Int] = [:]
            // The old code already held Swift tab objects. Reconstruct
            // slots to check the returned IDs only outside timed calls.
            if verifySlots {
                var offset = 0
                for row in rows {
                    for (i, id) in row.tabs.enumerated() where row.link || slots[id] == nil {
                        slots[id] = offset + i
                    }
                    offset += row.tabs.count
                }
            }
            for link in [true, false] {
                for row in rows where row.link == link {
                    now[row.key] = row.tabs.filter { claimed.insert($0).inserted }
                }
            }
            let before = placed
            var was: [UUID: (UUID, Int)] = [:]
            for (key, ids) in before {
                for (pos, id) in ids.enumerated() { was[id] = (key, pos) }
            }
            placed = now
            home = [:]
            for (key, ids) in now {
                for id in ids { home[id] = key }
            }
            var events = was.keys.filter { !claimed.contains($0) }.map { Event.close($0) }
            for row in rows {
                let key = row.key, ids = now[key] ?? []
                for id in ids {
                    guard let (old, index) = was[id] else {
                        events.append(.open(slots[id] ?? 0))
                        continue
                    }
                    if old != key {
                        events.append(.move(id, slot: slots[id] ?? 0, source: old, index: index, within: false))
                    }
                }
                for (index, id) in PhantomRuntime.moves(before: before[key] ?? [], now: ids) {
                    events.append(.move(id, slot: slots[id] ?? 0, source: key, index: index, within: true))
                }
            }
            return events
        }
    }

    private func newPlacement(_ core: PhantomExtensions, _ rows: [Row]) -> [Event] {
        var claims = PhantomExtensions.Claims()
        for row in rows {
            for id in row.tabs { claims.append(id, in: row.key, link: row.link) }
        }
        return core.place(claims, order: rows.map(\.key))
    }

    @Test func movingWithParkedDuplicatesAndPopoutsMatchesTheWindowSnapshot() {
        let w = (0..<4).map { _ in UUID() }
        let ids = (0..<97).map { _ in UUID() }
        let core = PhantomExtensions()
        var reference = Reference()
        for i in 0..<140 {
            var rows = (0..<3).map { n in
                Row(key: w[n], tabs: (0..<(i % 40)).map { ids[($0 * 7 + n * 13 + i) % ids.count] })
            }
            rows.append(Row(key: w[3], tabs: [ids[i % ids.count]], link: true))
            let expected = reference.place(rows)
            let actual = newPlacement(core, rows)
            // Both algorithms close the removed set before any other
            // notifications. Order within that set is unspecified.
            func closed(_ events: [Event]) -> Set<UUID> {
                Set(events.compactMap { if case let .close(id) = $0 { return id }; return nil })
            }
            let count = closed(expected).count
            #expect(closed(Array(actual.prefix(count))) == closed(expected))
            #expect(Array(actual.dropFirst(count)) == Array(expected.dropFirst(count)))
            #expect(w.allSatisfy { core.tabs($0) == (reference.placed[$0] ?? []) })
            #expect(ids.allSatisfy { core.home($0) == reference.home[$0] })
            #expect(newPlacement(core, rows).isEmpty)
        }
        let previous = core.tabs(w[1])
        #expect(core.close(w[1]) == previous)
        #expect(previous.allSatisfy { core.home($0) == nil })
        #expect(core.tabs(w[1]).isEmpty)
    }

    @Test func placementCost() {
        guard ProcessInfo.processInfo.environment["YAB_COORD_BENCH"] == "1" else { return }
        let ids = (0..<512).map { _ in UUID() }
        let first = UUID(), second = UUID()
        func layout(_ a: [UUID]) -> [Row] {
            [Row(key: first, tabs: Array(a.prefix(384))), Row(key: second, tabs: Array(a.suffix(128)))]
        }
        func time() -> UInt64 {
            var stamp = timespec()
            precondition(clock_gettime(CLOCK_THREAD_CPUTIME_ID, &stamp) == 0)
            return UInt64(stamp.tv_sec) * 1_000_000_000 + UInt64(stamp.tv_nsec)
        }
        let base = layout(ids)
        var swap = ids
        swap.swapAt(39, 40)
        let roll = Array(ids.dropFirst()) + [ids[0]]
        for (name, changed) in [("identical", base), ("two", layout(swap)), ("rotate", layout(roll))] {
            let core = PhantomExtensions()
            var old = Reference()
            let original = old.place(base)
            let initial = newPlacement(core, base)
            #expect(original == initial)
            let expected = old.place(changed)
            let updated = newPlacement(core, changed)
            #expect(expected == updated)
            var samples = [[Double](), [Double]()]
            var counts = [0, 0]
            for i in 0..<26 {
                for variant in (i.isMultiple(of: 2) ? [0, 1] : [1, 0]) {
                    let start = time()
                    for j in 0..<32 {
                        let rows = j.isMultiple(of: 2) ? base : changed
                        if variant == 0 {
                            counts[0] += old.place(rows, verifySlots: false).count
                        } else {
                            counts[1] += newPlacement(core, rows).count
                        }
                    }
                    let ns = time() - start
                    if i >= 2 { samples[variant].append(Double(ns) / 32_000) }
                }
            }
            #expect(counts[0] == counts[1])
            func median(_ values: [Double]) -> Double {
                let sorted = values.sorted()
                return (sorted[11] + sorted[12]) / 2
            }
            let ratios = zip(samples[0], samples[1]).map { $1 / $0 }
            print("COORD_PLACEMENT_US", name, median(samples[0]), median(samples[1]),
                  median(ratios), ratios.filter { $0 < 1 }.count, counts[0])
        }
    }

    @Test func coalescedDeliveryKeepsWindowOrderAndSeparatesTheNextTurn() {
        let core = PhantomExtensions()
        let first = UUID(), other = UUID(), gone = UUID()
        let a = UUID(), b = UUID(), c = UUID()
        core.rowChanged()
        core.activated(in: first, from: a, to: b)
        core.activated(in: first, from: b, to: a)
        core.activated(in: gone, from: b, to: c)
        _ = core.close(gone)
        core.activated(in: other, from: nil, to: c)
        core.activated(in: other, from: c, to: b)
        core.activated(in: first, from: a, to: nil)
        core.changed(c, [.title, .URL])
        core.changed(c, [.URL, .loading, .pinned])
        #expect(core.row)
        let batch = core.drain(order: [first, gone, other])
        core.changed(c, .title)
        #expect(!core.row && batch.row)
        #expect(batch.events == [
            Event.activate(first, from: a, to: nil), .activate(other, from: nil, to: b),
            .change(c, [.loading, .URL, .title, .pinned])
        ])
        #expect(core.drain(order: []).events == [Event.change(c, .title)])
        #expect(core.drain(order: []).events.isEmpty)
    }

    @Test func scopedDownloadEventsSurviveRingWrapAndReplay() async throws {
        let queue = PhantomDownloadEvents(capacity: 3, listeners: { [] }, wake: { _ in Issue.record("Unexpected wake") })
        let owner = NSObject(), other = NSObject()
        queue.emit("onCreated", 1, target: nil)
        queue.emit("onChanged", 2, target: nil)
        queue.emit("onDeterminingFilename", 3, target: owner)
        queue.emit("onErased", 4, target: nil)
        let page = await queue.events(after: nil, worker: nil, owner: owner, naming: false)
        #expect(page["seq"] as? Int == 4)
        #expect((page["events"] as? [Any])?.isEmpty == true)
        func values(_ answer: [String: Any]) throws -> [Int] {
            let rows = try #require(answer["events"] as? [[String: Any]])
            return rows.compactMap { $0["value"] as? Int }
        }
        let result = await queue.events(after: nil, worker: "reader", owner: owner, naming: true)
        let otherResult = await queue.events(after: 1, worker: "reader", owner: other, naming: false)
        #expect(try values(result) == [2, 3, 4])
        #expect(try values(otherResult) == [2, 4])
        let replay = await queue.events(after: nil, worker: "reader", owner: owner, naming: false)
        #expect(try values(replay) == [2, 3, 4])
        queue.forget("reader")
    }

    @Test func waitingPageGetsTheWholeBurstInOneReply() async throws {
        let queue = PhantomDownloadEvents(listeners: { [] }, wake: { _ in Issue.record("Unexpected wake") })
        DispatchQueue.main.async {
            queue.emit("onCreated", 1, target: nil)
            queue.emit("onChanged", 2, target: nil)
        }
        let reply = await queue.events(after: 0, worker: nil, owner: nil, naming: false)
        let events = try #require(reply["events"] as? [[String: Any]])
        #expect(events.compactMap { $0["name"] as? String } == ["onCreated", "onChanged"])
        #expect(reply["seq"] as? Int == 2)
    }

    @Test func aRetryCannotReceiveAnOldProgressSample() {
        let queue = PhantomDownloadQueue()
        let item = NSObject()
        defer { withExtendedLifetime(item) {} }
        let id = ObjectIdentifier(item)
        let initial = queue.start(id)
        let stale = Hoard.Step(fraction: 1, got: 100, total: 100)
        let latest = Hoard.Step(fraction: nil, got: 17, total: -1)
        var values: [ObjectIdentifier: Hoard.Step] = [:]
        #expect(initial.offer(stale))
        let live = queue.start(id)
        #expect(!live.offer(latest))
        #expect(!initial.offer(stale))
        #expect(queue.drain(timer: false, into: &values))
        #expect(values[id] == latest)
        #expect(!queue.drain(timer: true, into: &values))
        #expect(live.offer(stale))
        queue.stop(id)
        #expect(!queue.drain(timer: true, into: &values))
        #expect(values[id] == latest)
        #expect(!live.offer(stale))
    }

    @Test func onePendingDeliveryForEveryWindowOfProgress() {
        let queue = PhantomDownloadQueue()
        let objects = (0..<32).map { _ in NSObject() }
        defer { withExtendedLifetime(objects) {} }
        let keys = objects.map { ObjectIdentifier($0) }
        let observers = keys.map { queue.start($0) }
        var steps: [ObjectIdentifier: Hoard.Step] = [:]
        var deliveries = 0
        for tick in 0..<50 {
            for chunk in 1...2 {
                for (i, observer) in observers.enumerated() {
                    let n = Int64(tick * 2 + chunk)
                    let step = Hoard.Step(fraction: Double(n) / 100, got: n + Int64(i), total: 100 + Int64(i))
                    if observer.offer(step) { deliveries += 1 }
                }
            }
            #expect(queue.drain(timer: true, into: &steps))
            #expect(steps.count == keys.count)
        }
        #expect(deliveries == 50)
        #expect(keys.enumerated().allSatisfy { steps[$0.element]?.got == 100 + Int64($0.offset) })
    }
}
#endif
