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
#endif
