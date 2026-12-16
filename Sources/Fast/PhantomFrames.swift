#if PHANTOM_RUST
import Foundation
import PhantomTabs

extension PageStills.Key {
    private var viewport: PhantomViewport {
        PhantomViewport(width: size.width, height: size.height, scale: scale, zoom: zoom,
                        magnification: magnification, scroll: y, dark: dark)
    }

    func frameRefusal(for now: PageStills.Key, loose: Bool) -> String? {
        switch phantom_frame_match(viewport, now.viewport, loose || url == now.url, loose) {
        case 0: return nil
        case 1: return "address"
        case 2: return "size"
        case 3: return "scale"
        case 4: return "zoom"
        case 5: return "appearance"
        default: return "scroll"
        }
    }
}

/// Rust owns the order, pending captures, pressure policy and last
/// confirmed residency. Only the main actor touches the handle.
@MainActor
final class PhantomFrameCache {
    private final class Storage {
        let pointer = phantom_frames_new()!
        deinit { phantom_frames_free(pointer) }
    }

    private let storage = Storage()
    private var cache: OpaquePointer { storage.pointer }
    private var batch: [PhantomFrameAction] = []
    private var pending: [UInt] = []

    func queue(_ window: UInt) -> Bool { phantom_frames_queue(cache, window) }

    func drain(windows: Int) -> ArraySlice<UInt> {
        // Include a slot for the thumbnail-only request.
        if pending.count <= windows { pending = Array(repeating: 0, count: windows + 1) }
        let capacity = pending.count
        let count = phantom_frames_drain(cache, &pending, capacity)
        precondition((0...capacity).contains(count))
        return pending.prefix(count)
    }

    func hidden(_ token: UInt64, reading: Bool, now: Double) -> Double {
        phantom_frames_hidden(cache, token, reading, now)
    }

    func wake(now: Double) -> PhantomFrameWake { phantom_frames_wake(cache, now) }

    func begin(_ owner: UUID, now: Double, reuse: Double, matches: Bool) -> UInt64? {
        let token = phantom_frames_begin(cache, PhantomID(bytes: owner.uuid), now, reuse, matches)
        return token == 0 ? nil : token
    }

    @discardableResult
    func reply(_ owner: UUID, request: UInt64, finish: Bool) -> Bool {
        phantom_frames_reply(cache, PhantomID(bytes: owner.uuid), request, finish)
    }

    func store(_ owner: UUID, bytes: Int, drawn: Double, reduced: Bool) -> UInt64 {
        phantom_frames_store(cache, PhantomID(bytes: owner.uuid), bytes, drawn, reduced)
    }

    func move(_ token: UInt64, to owner: UUID, now: Double, loose: Bool) -> Bool {
        phantom_frames_move(cache, token, PhantomID(bytes: owner.uuid), now, loose)
    }

    func loose(_ token: UInt64) -> Bool { phantom_frames_loose(cache, token) }
    func touch(_ token: UInt64) { phantom_frames_touch(cache, token) }
    func clear() { phantom_frames_clear(cache) }

    func remove(_ owner: UUID, cancel: Bool) {
        phantom_frames_remove(cache, PhantomID(bytes: owner.uuid), cancel)
    }

    func near(_ owners: Set<UUID>) {
        let ids = owners.map { PhantomID(bytes: $0.uuid) }
        phantom_frames_near(cache, ids, ids.count)
    }

    func busy(_ token: UInt64, showing: Bool, reading: Bool) {
        phantom_frames_busy(cache, token, showing, reading)
    }

    func resident(_ token: UInt64, held: Bool) {
        phantom_frames_resident(cache, token, held)
    }

    func reduced(_ token: UInt64, bytes: Int) -> Bool {
        phantom_frames_reduced(cache, token, bytes)
    }

    /// At most one transition per live surface. Busy surfaces never
    /// receive a volatility command. Unchanged surfaces return no work.
    func changes(_ mode: Int, count: Int, budget: Int, whole: Int, kept: Int) -> ArraySlice<PhantomFrameAction> {
        if batch.count < count { batch = Array(repeating: PhantomFrameAction(), count: max(count, 16)) }
        let capacity = batch.count
        let n = phantom_frames_plan(cache, UInt8(mode), budget, whole, kept, &batch, capacity)
        precondition(n >= 0 && n <= count)
        return batch.prefix(n)
    }
}
#endif
