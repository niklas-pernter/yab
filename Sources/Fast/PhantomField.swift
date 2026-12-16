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
        let walk = PhantomQueryWalk()
        walk.begin(capacity: pool.count)
        for item in pool {
            let here = item.space == nil && (item.owner === browser || item.owner.spaceID == browser.spaceID)
            walk.append(item.tab, space: item.space, here: here, needle: needle)
        }
        return walk.finish(needle)
    }
}

/// Independent of the bookmark library's substring search. The command
/// field searches only word beginnings in page titles and hosts.
@MainActor
final class PhantomSavedPages {
    private struct Page {
        let title: String
        let url: URL
        let key: String
    }

    private let index: OpaquePointer
    private let pages: [Page]
    private let keys: [String: Int]
    private var hits: [Int]

    init(_ roots: [Bookmark]) {
        var pages: [Page] = []
        var bytes: [UInt8] = []
        var ends: [Int] = []
        var keys: [String: Int] = [:]
        var tokens: [Int] = []
        func walk(_ nodes: [Bookmark]) {
            for node in nodes {
                if let children = node.children { walk(children) }
                guard let raw = node.url, let url = URL(string: raw), Bookmark.keepable(url) else { continue }
                // Preserve Foundation URL normalization and Swift's canonical
                // string equality. Titles sharing one address share a token.
                let key = History.key(for: url)
                let token = keys[key] ?? keys.count
                keys[key] = token
                tokens.append(token)
                pages.append(Page(title: node.title, url: url, key: key))
                PhantomField.append(node.title, to: &bytes)
                bytes.append(32)
                PhantomField.append(url.host() ?? "", to: &bytes)
                ends.append(bytes.count)
            }
        }
        walk(roots)
        self.pages = pages
        self.keys = keys
        hits = [Int](repeating: 0, count: pages.count)
        index = phantom_saved_index(bytes, bytes.count, ends, tokens, ends.count)!
    }

    deinit { phantom_saved_names_free(index) }

    func matches(_ needle: String) -> [Suggestion] {
        matches(needle, excluding: [], among: []).saved
    }

    func matches(_ needle: String, excluding already: Set<String>, among places: [Suggestion])
        -> (saved: [Suggestion], found: [Suggestion]) {
        guard !pages.isEmpty else { return ([], places) }
        let excluded = already.compactMap { keys[$0] }
        var overlaps = places.map { PhantomSavedOverlap(key: keys[$0.key] ?? -1, matched: false) }
        var query = needle
        let count = query.withUTF8 { bytes in
            phantom_saved_batch(index, bytes.baseAddress, bytes.count, excluded, excluded.count,
                                &overlaps, places.count, &hits, pages.count)
        }
        let saved = hits.prefix(count).map { slot in
            let page = pages[slot]
            return Suggestion(key: page.key, title: page.title, url: page.url, kind: .visited, bookmarked: true)
        }
        guard !saved.isEmpty else { return ([], places) }
        var found = saved
        for i in places.indices where !overlaps[i].matched { found.append(places[i]) }
        return (saved, found)
    }
}
#endif
