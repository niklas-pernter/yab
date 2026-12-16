#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// Rust owns ticket ordering and the latest readable ticket for each file.
/// Native rows are immutable after submission. The lock covers publication,
/// batch pickup and retirement only, never encoding or file operations.
final class PhantomSaveQueue: @unchecked Sendable {
    private final class Request {
        let key: String
        let shape: Session.Shape
        let put: (Session.Shape) -> Bool

        init(file: URL, shape: Session.Shape, put: @escaping (Session.Shape) -> Bool) {
            key = file.absoluteString
            self.shape = shape
            self.put = put
        }
    }

    private let handle = phantom_saves_new()!
    private let lock = NSLock()
    private let queue: DispatchQueue
    private var requests: [UInt64: Request] = [:]

    init(queue: DispatchQueue = DispatchQueue(label: "yab.session", qos: .utility)) {
        self.queue = queue
    }

    deinit { phantom_saves_free(handle) }

    func pending(_ file: URL) -> Session.Shape? {
        var key = file.absoluteString
        lock.lock()
        defer { lock.unlock() }
        let ticket = key.withUTF8 { phantom_saves_pending(handle, $0.baseAddress, $0.count) }
        return requests[ticket]?.shape
    }

    func submit(file: URL, shape: Session.Shape, recovery: Bool, wait: Bool,
                put: @escaping (Session.Shape) -> Bool) {
        let request = Request(file: file, shape: shape, put: put)
        var key = request.key
        let completed = wait ? DispatchGroup() : nil
        lock.lock()
        let offer = key.withUTF8 { phantom_saves_offer(handle, $0.baseAddress, $0.count, recovery || wait) }
        requests[offer.ticket] = request
        if offer.schedule {
            queue.async(group: completed) { self.drain() }
        }
        lock.unlock()
        completed?.wait()
    }

    /// Insert the actual fence while publication is locked. A concurrent
    /// writer must never join a batch on the far side of settle or erase.
    func sync(_ work: @escaping @Sendable () -> Void) {
        let completed = DispatchGroup()
        lock.lock()
        phantom_saves_seal(handle)
        queue.async(group: completed, execute: work)
        lock.unlock()
        completed.wait()
    }

    private func take() -> [PhantomSaveStep] {
        lock.lock()
        defer { lock.unlock() }
        let count = phantom_saves_count(handle)
        var steps = [PhantomSaveStep](repeating: PhantomSaveStep(), count: count)
        let used = phantom_saves_take(handle, &steps, count)
        precondition(used == count)
        return steps
    }

    private func persist(_ ticket: UInt64) -> Bool {
        lock.lock()
        let request = requests[ticket]!
        lock.unlock()
        return request.put(request.shape)
    }

    private func retire(_ group: ArraySlice<PhantomSaveStep>) {
        lock.lock()
        let retired = group.map { requests.removeValue(forKey: $0.ticket)! }
        var key = retired[0].key
        key.withUTF8 { phantom_saves_finished(handle, $0.baseAddress, $0.count, group[group.startIndex].ticket) }
        lock.unlock()
        // Release even very large superseded rows outside the lock, before
        // the next file in a multi-window checkpoint starts encoding.
        withExtendedLifetime(retired) {}
    }

    private func drain() {
        let steps = take()
        var first = 0
        while first < steps.count {
            var end = first
            var landed = false
            repeat {
                // A malformed latest row or a failed atomic write must not
                // throw away an older valid row still waiting for this file.
                if !landed { landed = persist(steps[end].ticket) }
                end += 1
            } while end < steps.count && !steps[end].first
            retire(steps[first..<end])
            first = end
        }
    }
}
#endif
