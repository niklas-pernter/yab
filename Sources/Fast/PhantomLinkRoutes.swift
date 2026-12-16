#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// A single rule-set revision. Rust owns the compiled labels and wildcard
/// fragments. URL parsing, carried links and destinations stay in Swift.
final class PhantomLinkRoutes {
    let ordered: [LinkRoute]
    private let index: OpaquePointer?
    private let needsPath: Bool
    private let patterns: Bool

    init(_ rules: [LinkRoute], manual: Bool, fallback: @autoclosure () -> [LinkRoute]) {
        var bytes: [UInt8] = []
        var descriptors: [PhantomLinkRule] = []
        var hasPath = false
        var hasPattern = false
        descriptors.reserveCapacity(rules.count)
        for rule in rules {
            let pattern = rule.pattern
            if !pattern { bytes.append(contentsOf: rule.host.utf8) }
            let host = bytes.count
            let rest = pattern ? rule.site : rule.path
            bytes.append(contentsOf: rest.utf8)
            if !rest.isEmpty { hasPath = true }
            if pattern { hasPattern = true }
            descriptors.append(PhantomLinkRule(host: host, end: bytes.count,
                                               order: rule.specificityOrder ?? Int.max, pattern: pattern))
        }
        needsPath = hasPath
        patterns = hasPattern
        var order = [Int](repeating: 0, count: rules.count)
        index = rules.isEmpty ? nil : phantom_link_routes_new(bytes, bytes.count, descriptors, descriptors.count, manual, &order)
        ordered = index == nil ? fallback() : order.map { rules[$0] }
    }

    deinit {
        if let index { phantom_link_routes_free(index) }
    }

    func best(for link: URL) -> LinkRoute? {
        guard !ordered.isEmpty else { return nil }
        guard let index else { return LinkRoutes.best(ordered, for: link) }
        let url = LinkRoutes.carried(link)
        guard var host = url.host().map(LinkRoutes.bare), !host.isEmpty else { return nil }
        // A list of plain site rules needs only the host, even for a link
        // containing a large query. Keep both host spellings for patterns.
        var path = needsPath ? url.path(percentEncoded: false).lowercased() : ""
        var patternHost = patterns ? (url.host(percentEncoded: false).map(LinkRoutes.bare) ?? host) : ""
        var query = patterns ? (url.query(percentEncoded: false).map { "?" + $0.lowercased() } ?? "") : ""
        let slot = host.withUTF8 { h in
            path.withUTF8 { p in
                patternHost.withUTF8 { a in
                    query.withUTF8 { q in
                        phantom_link_routes_best(index, h.baseAddress, h.count, p.baseAddress, p.count,
                                                 a.baseAddress, a.count, q.baseAddress, q.count)
                    }
                }
            }
        }
        if slot == -1 { return LinkRoutes.best(ordered, for: link) }
        return ordered.indices.contains(slot) ? ordered[slot] : nil
    }
}
#endif
