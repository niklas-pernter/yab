#if PHANTOM_RUST
import Foundation
import PhantomTabs

@MainActor
final class PhantomIconQueue {
    struct Request {
        let host: String
        let page: URL
        let again: Bool
    }

    private let queue: OpaquePointer
    private var requests: [Request?] = []

    init(limit: Int) { queue = phantom_icon_queue(limit)! }
    deinit { phantom_icon_queue_free(queue) }

    /// Only the public origin returned by Favicons.front can reach this queue.
    /// Match Swift String equality when a site name contains Unicode.
    func offer(host: String, page: URL, again: Bool) -> Bool {
        var site = host.utf8.allSatisfy { $0 < 128 } ? host : host.precomposedStringWithCanonicalMapping
        let slot = site.withUTF8 { phantom_icon_offer(queue, $0.baseAddress, $0.count) }
        guard slot >= 0 else { return false }
        let request = Request(host: host, page: page, again: again)
        if slot == requests.count { requests.append(request) }
        else { requests[slot] = request }
        return true
    }

    func take() -> Request? {
        let slot = phantom_icon_take(queue)
        guard slot >= 0 else { return nil }
        let request = requests[slot]
        requests[slot] = nil
        return request
    }

    func finished() { phantom_icon_finished(queue) }

    nonisolated static func cutoff(_ uses: inout [UInt64], limit: Int) -> UInt64 {
        let count = uses.count
        return phantom_icon_cutoff(&uses, count, limit)
    }
}
#endif
