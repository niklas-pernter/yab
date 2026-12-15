#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// A word can match an ASCII prefix up to its first non-ASCII Character.
/// "Café" matches "caf" but "ßeta" must not acquire a new word "eta".
/// Keep Swift's grapheme boundaries for mixed titles and international hosts.
enum PhantomField {
    static func append(_ text: String, to bytes: inout [UInt8]) {
        let lower = text.lowercased()
        if lower.utf8.allSatisfy({ $0 < 128 }) {
            bytes.append(contentsOf: lower.utf8)
        } else {
            for word in Wording.split(lower) {
                bytes.append(contentsOf: word.prefix(while: \.isASCII).utf8)
                bytes.append(32)
            }
        }
    }

    static func supports(_ needle: String) -> Bool {
        needle.utf8.allSatisfy { $0 < 128 && $0 != 13 && $0 != 10 }
    }
}

/// The tab retains only its own entry. Replacing a tab with the same UUID
/// cannot carry its old name across a window or privacy boundary.
final class PhantomTabName {
    let label: String
    let title: String
    let home: String?
    let url: URL
    let handle: OpaquePointer
    let unicodeAddress: String?

    init(label: String, title: String, home: String?, url: URL) {
        self.label = label
        self.title = title
        self.home = home
        self.url = url
        var text: [UInt8] = []
        // Many sleeping tabs show their page title verbatim.
        let names = label == title ? label : label + " " + title
        PhantomField.append(home.map { names + " " + $0 } ?? names, to: &text)
        text.append(32)
        PhantomField.append(url.host() ?? "", to: &text)
        let pretty = Address.pretty(url)
        unicodeAddress = pretty.utf8.allSatisfy { $0 < 128 } ? nil : pretty
        let address = unicodeAddress == nil ? Array(pretty.utf8) : []
        handle = phantom_page_name(text, text.count, address, address.count)!
    }

    deinit { phantom_page_name_free(handle) }

    @MainActor static func current(_ tab: Tab, url: URL) -> PhantomTabName {
        let label = tab.label
        if let name = tab.fieldName, name.url == url, name.title == tab.title,
           name.home == tab.homeTitle, name.label == label { return name }
        let name = PhantomTabName(label: label, title: tab.title, home: tab.homeTitle, url: url)
        tab.fieldName = name
        return name
    }

    @MainActor static func matches(_ needle: String, in browser: Browser,
                                   pool: [(owner: Browser, tab: Tab, space: UUID?)]) -> (rows: [Suggestion], named: Bool) {
        var pages: [PhantomOpenPage] = []
        var names: [PhantomTabName] = []
        var slots: [Int] = []
        pages.reserveCapacity(pool.count)
        names.reserveCapacity(pool.count)
        slots.reserveCapacity(pool.count)
        for (slot, item) in pool.enumerated() {
            guard let url = item.tab.address else { continue }
            let name = current(item.tab, url: url)
            let here = item.space == nil && (item.owner === browser || item.owner.spaceID == browser.spaceID)
            names.append(name)
            slots.append(slot)
            pages.append(PhantomOpenPage(name: name.handle, touched: item.tab.touched.timeIntervalSinceReferenceDate,
                                         here: here, loose: name.unicodeAddress?.contains(needle) ?? false))
        }
        var hits = [Int](repeating: 0, count: 6)
        let query = Array(needle.utf8)
        let result = withExtendedLifetime(names) {
            phantom_open_pages(pages, pages.count, query, query.count, &hits)
        }
        let rows = hits.prefix(result.count).map { slot in
            let item = pool[slots[slot]]
            let name = names[slot]
            return Suggestion(key: name.label, title: Tab.place(name.url), url: name.url,
                              kind: .open, tab: item.tab.id, space: item.space)
        }
        return (rows, result.named)
    }
}

/// Independent of the bookmark library's substring search. The command
/// field searches only word beginnings in page titles and hosts.
final class PhantomSavedPages {
    private struct Page {
        let title: String
        let url: URL
        let key: String
    }

    private let index: OpaquePointer
    private let pages: [Page]

    init(_ roots: [Bookmark]) {
        var pages: [Page] = []
        var bytes: [UInt8] = []
        var ends: [Int] = []
        func walk(_ nodes: [Bookmark]) {
            for node in nodes {
                if let children = node.children { walk(children) }
                guard let raw = node.url, let url = URL(string: raw), Bookmark.keepable(url) else { continue }
                pages.append(Page(title: node.title, url: url, key: History.key(for: url)))
                PhantomField.append(node.title, to: &bytes)
                bytes.append(32)
                PhantomField.append(url.host() ?? "", to: &bytes)
                ends.append(bytes.count)
            }
        }
        walk(roots)
        self.pages = pages
        index = phantom_saved_names(bytes, bytes.count, ends, ends.count)!
    }

    deinit { phantom_saved_names_free(index) }

    func matches(_ needle: String) -> [Suggestion] {
        let query = Array(needle.utf8)
        var hits = [Int](repeating: 0, count: pages.count)
        let count = phantom_saved_matches(index, query, query.count, &hits, pages.count)
        var seen = Set<String>()
        return hits.prefix(count).compactMap { slot in
            let page = pages[slot]
            // A later bookmark for the same address can have a different
            // name. Deduplicate only the entries that actually matched.
            guard seen.insert(page.key).inserted else { return nil }
            return Suggestion(key: page.key, title: page.title, url: page.url, kind: .visited, bookmarked: true)
        }
    }
}
#endif
