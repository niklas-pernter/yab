import Foundation

/// Names are words, rather than arbitrary substrings of a title or URL path.
enum SavedPageMatch {
    static func matches(_ text: String, title: String, url: URL?) -> Bool {
        let words = Wording.split(text.lowercased())
        guard !words.isEmpty else { return false }
        let names = Wording.split(title.lowercased()) + Wording.split(url?.host()?.lowercased() ?? "")
        return words.allSatisfy { word in names.contains { $0.hasPrefix(word) } }
    }
}

extension Browser {
    #if PHANTOM_RUST
    func savedPlaces(matching text: String, excluding already: Set<String>, among places: [Suggestion])
        -> (saved: [Suggestion], found: [Suggestion]) {
        let needle = text.lowercased()
        if PhantomField.supports(needle) {
            return bookmarks.indexedFieldPages.matches(needle, excluding: already, among: places)
        }
        let saved = Self.savedPageRows(in: bookmarks.roots, matching: text).filter { !already.contains($0.key) }
        let keys = Set(saved.map(\.key))
        return (saved, saved + places.filter { !keys.contains($0.key) })
    }
    #endif

    /// Saved names get their own pass so a frequent history entry cannot
    /// crowd a bookmark out of the history provider's limited result set.
    func savedPageRows(matching text: String) -> [Suggestion] {
        #if PHANTOM_RUST
        let needle = text.lowercased()
        if PhantomField.supports(needle) { return bookmarks.pageMatches(needle) }
        #endif
        return Self.savedPageRows(in: bookmarks.roots, matching: text)
    }

    static func savedPageRows(in roots: [Bookmark], matching text: String) -> [Suggestion] {
        var rows: [Suggestion] = []
        var seen = Set<String>()
        func walk(_ nodes: [Bookmark]) {
            for node in nodes {
                if let children = node.children { walk(children) }
                guard let address = node.url, let url = URL(string: address), Bookmark.keepable(url),
                      SavedPageMatch.matches(text, title: node.title, url: url) else { continue }
                let key = History.key(for: url)
                guard seen.insert(key).inserted else { continue }
                rows.append(Suggestion(key: key, title: node.title, url: url, kind: .visited, bookmarked: true))
            }
        }
        walk(roots)
        return rows
    }
}
