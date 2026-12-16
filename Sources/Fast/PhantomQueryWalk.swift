#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// One field edit. The scratch arrays release their names after every
/// pass. Rust retains only revision numbers and match flags between keys.
@MainActor
final class PhantomQueryWalk {
    private final class Storage {
        let pointer = phantom_query_walk_new()!
        deinit { phantom_query_walk_free(pointer) }
    }

    private let storage: Storage?
    let privately: Bool?
    private(set) var collecting = false
    private var pages: [PhantomOpenPage] = []
    private var sources: [(name: PhantomTabName, tab: Tab.ID, space: UUID?)] = []
    private var hits = [Int](repeating: 0, count: 6)

    /// A lookup outside the field has no previous query to extend.
    init(privately: Bool? = nil) {
        self.privately = privately
        storage = privately == nil ? nil : Storage()
    }

    func begin(capacity: Int) {
        collecting = true
        pages.reserveCapacity(capacity)
        sources.reserveCapacity(capacity)
    }

    func append(_ tab: Tab, space: UUID?, here: Bool, needle: String) {
        guard let url = tab.address else { return }
        let name = PhantomTabName.current(tab, url: url)
        sources.append((name, tab.id, space))
        pages.append(PhantomOpenPage(name: name.handle, touched: tab.touched.timeIntervalSinceReferenceDate,
                                     here: here, loose: name.unicodeAddress?.contains(needle) ?? false))
    }

    func finish(_ needle: String) -> (rows: [Suggestion], named: Bool) {
        defer {
            pages.removeAll(keepingCapacity: true)
            sources.removeAll(keepingCapacity: true)
            collecting = false
        }
        var text = needle
        let result = text.withUTF8 { bytes in
            if let storage {
                return phantom_query_walk_match(storage.pointer, pages, pages.count, bytes.baseAddress, bytes.count, &hits)
            }
            return phantom_open_pages(pages, pages.count, bytes.baseAddress, bytes.count, &hits)
        }
        let rows = hits.prefix(result.count).map { slot in
            let source = sources[slot]
            let name = source.name
            return Suggestion(key: name.label, title: Tab.place(name.url), url: name.url,
                              kind: .open, tab: source.tab, space: source.space)
        }
        return (rows, result.named)
    }
}
#endif
