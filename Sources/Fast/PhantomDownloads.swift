#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// The main actor holds the map back to live transfers. Observers only
/// retain a token and the Rust queue, which serializes concurrent offers.
@MainActor
final class PhantomDownloadQueue {
    fileprivate final class Storage: @unchecked Sendable {
        let handle = phantom_downloads_new()!
        deinit { phantom_downloads_free(handle) }
    }

    struct Ticket: Sendable {
        fileprivate let storage: Storage
        fileprivate let token: UInt64

        /// True only for the first update before the shared timer fires.
        func offer(_ step: Hoard.Step) -> Bool {
            let sample = PhantomDownloadSample(token: token, got: step.got, total: step.total,
                                               fraction: step.fraction ?? 0, known: step.fraction != nil)
            return phantom_downloads_offer(storage.handle, sample)
        }
    }

    private let storage = Storage()
    private var tokens: [ObjectIdentifier: UInt64] = [:]
    private var owners: [UInt64: ObjectIdentifier] = [:]
    private var batch: [PhantomDownloadSample] = []

    func start(_ id: ObjectIdentifier) -> Ticket {
        stop(id)
        let token = phantom_downloads_start(storage.handle)
        tokens[id] = token
        owners[token] = id
        return Ticket(storage: storage, token: token)
    }

    func stop(_ id: ObjectIdentifier) {
        guard let token = tokens.removeValue(forKey: id) else { return }
        owners[token] = nil
        phantom_downloads_stop(storage.handle, token)
    }

    func drain(timer: Bool, into steps: inout [ObjectIdentifier: Hoard.Step]) -> Bool {
        let capacity = owners.count
        if batch.count < capacity {
            batch = Array(repeating: PhantomDownloadSample(), count: capacity)
        }
        let n = phantom_downloads_drain(storage.handle, timer, &batch, capacity)
        precondition(n >= 0 && n <= capacity)
        var changed = false
        for sample in batch.prefix(n) {
            guard let id = owners[sample.token] else { continue }
            let step = Hoard.Step(fraction: sample.known ? sample.fraction : nil, got: sample.got, total: sample.total)
            if steps[id] != step {
                steps[id] = step
                changed = true
            }
        }
        return changed
    }
}

final class PhantomDockIndex {
    private let handle = phantom_dock_new()!
    deinit { phantom_dock_free(handle) }

    @MainActor func report(_ window: ObjectIdentifier, _ downloads: [DockProgress.Bytes]) -> Double? {
        Self.read(handle, key: UInt(bitPattern: window), downloads)
    }

    static func fraction(_ downloads: [DockProgress.Bytes]) -> Double? {
        read(nil, key: 0, downloads)
    }

    private static func read(_ index: OpaquePointer?, key: UInt, _ downloads: [DockProgress.Bytes]) -> Double? {
        let items = downloads.map { PhantomDownloadBytes(got: $0.got, total: $0.total) }
        let result = phantom_dock_report(index, key, items, items.count)
        return result.isNaN ? nil : result
    }
}

/// Rust keeps the sequence, audiences, worker acknowledgments and pending
/// questions. WebKit payloads and continuations stay on the main actor.
@MainActor
final class PhantomDownloadEvents {
    typealias Reply = [String: Any]
    private let handle: OpaquePointer
    private var payloads: [Reply]
    private var slots: [Int]
    private var replies: [PhantomQuestion] = []
    private var waiting: [UInt64: CheckedContinuation<Reply, Never>] = [:]
    private var sequence = 0
    private var next: UInt64 = 0
    private var workers: [String: UInt64] = [:]
    private let owners = NSMapTable<AnyObject, NSNumber>(
        keyOptions: [.weakMemory, .objectPointerPersonality], valueOptions: .strongMemory)
    private let listeners: () -> Set<String>
    private let wake: (String) -> Void
    private let timer = DispatchSource.makeTimerSource(queue: .main)
    private var scheduled: UInt64 = 0

    init(capacity: Int = 400, listeners: @escaping () -> Set<String>, wake: @escaping (String) -> Void) {
        precondition(capacity > 0)
        handle = phantom_delivery_new(capacity)!
        payloads = Array(repeating: [:], count: capacity)
        slots = Array(repeating: 0, count: capacity)
        self.listeners = listeners
        self.wake = wake
        timer.setEventHandler { [weak self] in
            MainActor.assumeIsolated {
                self?.scheduled = 0
                self?.tick()
            }
        }
        timer.resume()
    }

    deinit {
        timer.cancel()
        phantom_delivery_free(handle)
    }

    var mark: Reply { ["seq": sequence, "events": []] }

    // A new controller at a reused address must never inherit a filename
    // request left in the ring by an older controller.
    private func audience(_ owner: AnyObject?) -> UInt64 {
        guard let owner else { return 0 }
        if let id = owners.object(forKey: owner) { return id.uint64Value }
        next += 1
        owners.setObject(NSNumber(value: next), forKey: owner)
        return next
    }

    private func worker(_ id: String) -> UInt64 {
        if let known = workers[id] { return known }
        next += 1
        workers[id] = next
        return next
    }

    func forget(_ id: String) {
        if let key = workers.removeValue(forKey: id) { phantom_delivery_forget(handle, key) }
    }

    func emit(_ name: String, _ value: Any, target: AnyObject?) {
        let event = phantom_delivery_emit(handle, audience(target))
        sequence = Int(event.seq)
        payloads[event.slot] = ["name": name, "value": value]
        if event.flush { DispatchQueue.main.async { self.tick() } }
    }

    func events(after: Int?, worker id: String?, owner: AnyObject?, naming: Bool) async -> Reply {
        let question = phantom_delivery_poll(handle, DispatchTime.now().uptimeNanoseconds, audience(owner),
                                             id.map(worker) ?? 0, UInt64(max(0, after ?? 0)), after != nil, naming)
        if question.token == 0 { return answer(question) }
        return await withCheckedContinuation { continuation in
            waiting[question.token] = continuation
            arm(phantom_delivery_deadline(handle))
        }
    }

    private func answer(_ question: PhantomQuestion) -> Reply {
        let count = phantom_delivery_slots(handle, question, &slots, slots.count)
        return ["seq": sequence, "events": slots.prefix(count).map { payloads[$0] }]
    }

    private func arm(_ deadline: UInt64) {
        guard scheduled != deadline else { return }
        scheduled = deadline
        timer.schedule(deadline: deadline == 0 ? .distantFuture : DispatchTime(uptimeNanoseconds: deadline))
    }

    private func tick() {
        let ids = listeners()
        if replies.count < waiting.count {
            replies = Array(repeating: PhantomQuestion(), count: waiting.count)
        }
        let batch = phantom_delivery_tick(handle, DispatchTime.now().uptimeNanoseconds, !ids.isEmpty,
                                          &replies, replies.count)
        arm(batch.deadline)
        for question in replies.prefix(batch.count) {
            waiting.removeValue(forKey: question.token)?.resume(returning: answer(question))
        }
        guard batch.wake != 0 else { return }
        for id in ids where phantom_delivery_wake(handle, worker(id), batch.wake) { wake(id) }
    }
}
#endif
