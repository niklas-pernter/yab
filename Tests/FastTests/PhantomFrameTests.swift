#if PHANTOM_RUST
import AppKit
import IOSurface
import PhantomTabs
import Testing
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomFrameTests {
    @Test func captureExpiryAndInvalidationSpanBothCallbacks() throws {
        let cache = PhantomFrameCache()
        let id = UUID()
        let first = try #require(cache.begin(id, now: 1, reuse: 2, matches: false))
        #expect(cache.reply(id, request: first, finish: false))
        #expect(cache.begin(id, now: 4.9, reuse: 2, matches: false) == nil)
        let next = try #require(cache.begin(id, now: 5, reuse: 2, matches: false))
        #expect(!cache.reply(id, request: first, finish: true))
        #expect(cache.reply(id, request: next, finish: true))
        #expect(!cache.reply(id, request: next, finish: true))
        let token = cache.store(id, bytes: 30, drawn: 5, reduced: false)
        #expect(cache.begin(id, now: 6, reuse: 2, matches: true) == nil)
        let updated = try #require(cache.begin(id, now: 6, reuse: 2, matches: false))
        let other = UUID()
        #expect(cache.move(token, to: other, now: 7, loose: true))
        #expect(!cache.reply(id, request: updated, finish: true))
        #expect(cache.loose(token))
        let pending = try #require(cache.begin(other, now: 9, reuse: 2, matches: true))
        cache.clear()
        #expect(!cache.reply(other, request: pending, finish: true))
        #expect(!cache.loose(token))
        let fresh = try #require(cache.begin(other, now: 10, reuse: 2, matches: true))
        _ = cache.changes(PhantomFrameCritical, count: 0, budget: 10, whole: 3, kept: 2)
        #expect(!cache.reply(other, request: fresh, finish: true))
    }

    @Test func recencyPressureAndResidencyAreIncremental() {
        let ids = (0..<8).map { _ in UUID() }
        let cache = PhantomFrameCache()
        let tokens = ids.enumerated().map { cache.store($1, bytes: 32, drawn: Double($0), reduced: true) }
        func plan(_ mode: Int) -> [UInt64: Int] {
            let actions = cache.changes(mode, count: ids.count, budget: 256, whole: 3, kept: 2)
            return Dictionary(uniqueKeysWithValues: actions.map { ($0.token, Int($0.action)) })
        }
        let first = plan(PhantomFrameFit)
        #expect(first.count == 8)
        for (i, token) in tokens.enumerated() {
            #expect(first[token] == (i >= 4 ? PhantomFrameHold : PhantomFrameLoosen))
            cache.resident(token, held: i >= 4)
        }
        #expect(plan(PhantomFrameFit).isEmpty)
        cache.touch(tokens[0])
        #expect(plan(PhantomFrameFirm) == [tokens[0]: PhantomFrameHold, tokens[4]: PhantomFrameLoosen])
        cache.resident(tokens[0], held: true)
        cache.resident(tokens[4], held: false)
        cache.busy(tokens[1], showing: true, reading: false)
        let warning = plan(PhantomFrameWarning)
        #expect(Set(warning.keys) == Set(tokens[2...6]))
        #expect(warning.values.allSatisfy { $0 == PhantomFrameDrop })
        let critical = plan(PhantomFrameCritical)
        #expect(Set(critical.keys) == [tokens[7], tokens[0]])
        #expect(plan(PhantomFrameCritical).isEmpty)
        cache.busy(tokens[1], showing: false, reading: false)
        #expect(plan(PhantomFrameCritical) == [tokens[1]: PhantomFrameDrop])
    }

    @Test func resizingRechecksReadersSizeAndSurfaceIdentity() throws {
        let cache = PhantomFrameCache()
        let id = UUID(), near = UUID(), front = UUID()
        let original = cache.store(id, bytes: 80, drawn: 0, reduced: false)
        _ = cache.store(near, bytes: 40, drawn: 1, reduced: false)
        _ = cache.store(front, bytes: 40, drawn: 2, reduced: false)
        cache.near([near])
        func action() -> Int? {
            let changes = cache.changes(PhantomFrameFit, count: 3, budget: 100, whole: 1, kept: 2)
            return changes.first { $0.token == original }.map { Int($0.action) }
        }
        #expect(action() == PhantomFrameReduce)
        #expect(action() == nil)
        cache.busy(original, showing: false, reading: true)
        #expect(!cache.reduced(original, bytes: 20))
        cache.busy(original, showing: false, reading: false)
        #expect(action() == PhantomFrameReduce)
        #expect(cache.reduced(original, bytes: 24))
        #expect(action() == PhantomFrameDrop)
        let replacement = cache.store(id, bytes: 80, drawn: 3, reduced: false)
        #expect(replacement != original)
        #expect(!cache.reduced(original, bytes: 20))
    }

    /// One maintenance pass after promoting the least recent preview.
    /// All images have already been reduced and the budget holds twelve
    /// out of twenty-four surfaces resident. Include the kernel calls.
    @Test func repeatedMaintenanceCost() throws {
        guard ProcessInfo.processInfo.environment["YAB_FRAME_BENCH"] == "1" else { return }
        let ids = (0..<24).map { _ in UUID() }
        let cache = PhantomFrameCache()
        enum InvalidSample: Error {
            case allocation, lock, unlock
            case kernel(kern_return_t, previous: UInt32)
            case unexpectedEviction
            case unexpectedAction(UInt8)
        }
        func make() throws -> [UUID: IOSurface] {
            var frames: [UUID: IOSurface] = [:]
            for id in ids {
                let surface = IOSurface(properties: [
                    .width: 320, .height: 256, .bytesPerElement: 4, .bytesPerRow: 1280,
                    .allocSize: 327680, .pixelFormat: kCVPixelFormatType_32BGRA
                ])
                guard let frame = surface else { throw InvalidSample.allocation }
                guard frame.lock(options: [], seed: nil) == KERN_SUCCESS else { throw InvalidSample.lock }
                memset(frame.baseAddress, 0x78, frame.allocationSize)
                guard frame.unlock(options: [], seed: nil) == KERN_SUCCESS else { throw InvalidSample.unlock }
                frames[id] = frame
            }
            return frames
        }
        let before = try make(), after = try make()
        let budget = before.values.reduce(0) { $0 + $1.allocationSize }
        let near = Set(ids.suffix(5))
        cache.near(near)
        var used: [UUID: Double] = [:]
        var tokens: [UInt64] = []
        for (i, id) in ids.enumerated() {
            used[id] = Double(i)
            tokens.append(cache.store(id, bytes: after[id]!.allocationSize, drawn: Double(i), reduced: true))
        }
        func transition(_ surface: IOSurface, _ hold: Bool) throws {
            var previous = PageStills.nonVolatile
            let result = surface.setPurgeable(hold ? PageStills.nonVolatile : PageStills.volatile, oldState: &previous)
            // A concurrent build can pressure the kernel into reclaiming
            // volatile frames. Reject the sample without trapping the runner.
            guard result == KERN_SUCCESS && previous != PageStills.empty else {
                throw InvalidSample.kernel(result, previous: previous.rawValue)
            }
        }
        func fullPass() throws -> Int {
            let plan = PhantomTabPolicy.previews(before.map { id, frame in
                PageStills.Entry(owner: id, used: used[id]!, bytes: frame.allocationSize, reduced: true,
                                 near: near.contains(id), showing: false)
            }, budget: budget, whole: PageStills.whole)
            guard plan.drop.isEmpty && plan.reduce.isEmpty else { throw InvalidSample.unexpectedEviction }
            let rows = Array(before)
            let values = rows.map { (used: used[$0.key]!, bytes: $0.value.allocationSize, busy: false) }
            let changes = PhantomRuntime.residency(values, minimum: PageStills.kept, budget: budget / 2)
            for item in changes { try transition(rows[item.slot].value, item.hold) }
            return changes.count
        }
        func incrementalPass() throws -> Int {
            let changes = cache.changes(PhantomFrameFit, count: ids.count, budget: budget,
                                        whole: PageStills.whole, kept: PageStills.kept)
            for item in changes {
                guard Int(item.action) == PhantomFrameHold || Int(item.action) == PhantomFrameLoosen else {
                    throw InvalidSample.unexpectedAction(item.action)
                }
                let hold = Int(item.action) == PhantomFrameHold
                try transition(after[UUID(uuid: item.owner.bytes)]!, hold)
                cache.resident(item.token, held: hold)
            }
            return changes.count
        }
        func time() -> UInt64 {
            var stamp = timespec()
            precondition(clock_gettime(CLOCK_THREAD_CPUTIME_ID, &stamp) == 0)
            return UInt64(stamp.tv_sec) * 1_000_000_000 + UInt64(stamp.tv_nsec)
        }
        #expect(try fullPass() == ids.count)
        #expect(try incrementalPass() == ids.count)
        #expect(try incrementalPass() == 0)
        var samples = [[Double](), [Double]()]
        var calls = [0, 0]
        for iteration in 0..<26 {
            for variant in (iteration.isMultiple(of: 2) ? [0, 1] : [1, 0]) {
                let start = time()
                for i in ids.indices {
                    if variant == 0 {
                        used[ids[i]] = Double((iteration + 1) * ids.count + i)
                        calls[0] += try fullPass()
                    } else {
                        cache.touch(tokens[i])
                        calls[1] += try incrementalPass()
                    }
                }
                let ns = time() - start
                if iteration >= 2 { samples[variant].append(Double(ns) / Double(ids.count) / 1000) }
            }
        }
        #expect(calls == [26 * 24 * 24, 26 * 24 * 2])
        for id in ids {
            var expected = PageStills.nonVolatile, actual = PageStills.nonVolatile
            try #require(before[id]!.setPurgeable(PageStills.nonVolatile, oldState: &expected) == KERN_SUCCESS)
            try #require(after[id]!.setPurgeable(PageStills.nonVolatile, oldState: &actual) == KERN_SUCCESS)
            #expect(expected == actual)
        }
        let medians = samples.map { sample -> Double in
            let sorted = sample.sorted()
            return (sorted[11] + sorted[12]) / 2
        }
        print("PHANTOM_FRAME calls=\(calls) cpu_us before=\(medians[0]) after=\(medians[1])")
    }
}
#endif
