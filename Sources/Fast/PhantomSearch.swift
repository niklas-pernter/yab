#if PHANTOM_RUST
import Foundation
import PhantomTabs

struct PhantomWording {
    private let name: [UInt8]
    private let words: [UInt8]

    init?(name: String, words: String) {
        guard name.utf8.allSatisfy({ $0 < 128 }), words.utf8.allSatisfy({ $0 < 128 }) else { return nil }
        self.name = Array(name.utf8)
        self.words = Array(words.utf8)
    }

    func score(_ needle: String) -> Double? {
        var query = needle
        let score = query.withUTF8 { phantom_word_score(name, name.count, words, words.count, $0.baseAddress, $0.count) }
        return score > 0 ? score : nil
    }
}

/// Rebuild the normalized text once per bookmark revision. Retain no
/// Bookmark values. The place still owns traversal, sections and ordering.
final class PhantomBookmarkIndex {
    private var revision: Int?
    private var bytes: [UInt8] = []
    private var ends: [Int] = []
    private var ids: [UUID] = []
    private var indexed: Set<UUID> = []
    private var unique = true

    private func rebuild(_ roots: [Bookmark], revision: Int) {
        bytes.removeAll(keepingCapacity: true)
        ends.removeAll(keepingCapacity: true)
        ids.removeAll(keepingCapacity: true)
        indexed.removeAll(keepingCapacity: true)
        var seen: Set<UUID> = []
        func add(_ nodes: [Bookmark]) {
            for node in nodes {
                if !seen.insert(node.id).inserted { unique = false }
                let hay = (node.title + " " + (node.url ?? "")).lowercased()
                if hay.utf8.allSatisfy({ $0 < 128 }) {
                    bytes.append(contentsOf: hay.utf8)
                    ends.append(bytes.count)
                    ids.append(node.id)
                    indexed.insert(node.id)
                }
                if let children = node.children { add(children) }
            }
        }
        unique = true
        add(roots)
        self.revision = revision
    }

    func matches(_ roots: [Bookmark], revision: Int, words: [String]) -> ((UUID) -> Bool?)? {
        guard !words.isEmpty else { return nil }
        let query = Array(words.joined(separator: " ").utf8)
        guard query.allSatisfy({ $0 < 128 }) else { return nil }
        if self.revision != revision { rebuild(roots, revision: revision) }
        guard unique else { return nil }
        var hits = [Int](repeating: 0, count: ids.count)
        let count = phantom_bookmarks(bytes, bytes.count, ends, ends.count, query, query.count, &hits)
        let found = Set(hits.prefix(count).map { ids[$0] })
        return { [indexed] id in indexed.contains(id) ? found.contains(id) : nil }
    }
}
#endif
