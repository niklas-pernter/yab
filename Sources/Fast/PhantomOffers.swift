#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// Each plan lasts for one field update. Swift retains the native payloads
/// and applies site policy. Rust sees only scores, flags and local indices.
@MainActor
enum PhantomOffers {
    /// Keep Swift's Unicode string equality, including canonical equivalents.
    /// Zero is reserved for a missing key. Never use a hash as an identity.
    private struct Keys {
        var entries: [String: Int] = [:]

        mutating func token(_ key: String) -> Int {
            if let existing = entries[key] { return existing }
            let next = entries.count + 1
            entries[key] = next
            return next
        }
    }

    /// The field usually needs only two ranked actions. Sort positions,
    /// leaving all the other suggestion payloads where they were built.
    static func ranked(_ matches: [(Suggestion, Double)]) -> LazyMapSequence<[Int], (Suggestion, Double)> {
        var order = [Int](repeating: 0, count: matches.count)
        if matches.count > 1 {
            let scores = matches.map(\.1)
            phantom_offer_actions(scores, scores.count, &order)
        }
        return order.lazy.map { matches[$0] }
    }

    static func places(_ found: [Suggestion], already: Set<String>, open: Int, whole: String?) -> [Suggestion] {
        guard !found.isEmpty else { return [] }
        let flags = found.map { PhantomOfferPlace(blocked: already.contains($0.key), completion: $0.key == whole) }
        var order = [Int](repeating: 0, count: flags.count)
        let count = phantom_offer_places(flags, flags.count, open, &order)
        return order.prefix(count).map { found[$0] }
    }

    /// Remote jumps stay distinct. Each URL can also offer one copy in
    /// the current space, reusing any saved title, bookmark and visit data.
    static func append(_ remote: [Suggestion], places: [Suggestion], already: Set<String>, copies: Bool,
                       to list: inout [Suggestion]) -> [Suggestion] {
        guard copies, !remote.isEmpty else {
            list.append(contentsOf: remote)
            list.append(contentsOf: places)
            return []
        }
        var keys = Keys()
        let urls = remote.map { row in row.url.map(History.key(for:)) }
        let tabs = urls.map { key -> Int in
            guard let key, !already.contains(key) else { return 0 }
            return keys.token(key)
        }
        let known = places.map { row in row.url.map { keys.token(History.key(for: $0)) } ?? 0 }
        var routes = [PhantomOfferRoute](repeating: PhantomOfferRoute(), count: tabs.count + known.count)
        phantom_offer_routes(tabs, tabs.count, known, known.count, &routes)
        var destinations: [Suggestion] = []
        for (index, jump) in remote.enumerated() {
            let route = routes[index]
            if route.use, let key = urls[index] {
                var destination = route.source == -1 ? Suggestion(key: key, title: jump.key, url: jump.url, kind: .known)
                    : places[route.source]
                destination.opensHere = true
                list.append(destination)
                destinations.append(destination)
            }
            list.append(jump)
        }
        for index in places.indices where routes[tabs.count + index].use { list.append(places[index]) }
        return destinations
    }

    /// One permutation covers web completions, reader placement and the
    /// exact-name rule. Return keeps its own independent selection.
    static func order(_ suggested: [Suggestion], into list: [Suggestion], lead: Int?, readable: Bool = false,
                      command: Command? = nil, target: String? = nil, page: String? = nil) -> (list: [Suggestion], lead: Int?) {
        guard !suggested.isEmpty || command != nil || target != nil || page != nil
                || (readable && list.contains { $0.kind == .command(.reader) }) else { return (list, lead) }
        let needSites = suggested.contains(where: \.engine)
        let needWords = !suggested.isEmpty && list.contains { $0.kind == .asked }
        let leading = lead.flatMap { list.indices.contains($0) ? list[$0].id : nil }
        var sites = Keys(), words = Keys()
        var rows: [PhantomOfferRow] = []
        rows.reserveCapacity(list.count + suggested.count)
        func add(_ row: Suggestion, web: Bool) {
            var input = PhantomOfferRow()
            if needSites, (!web || row.engine), let url = row.url { input.site = sites.token(SearchSuggestions.stripped(url)) }
            if needWords, web ? !row.engine : row.kind == .asked { input.word = words.token(row.key.lowercased()) }
            if let command, row.kind == .command(command) {
                input.exact = 1
            } else if let target, row.menuTargetID == target {
                input.exact = 2
            } else if let page, row.id == page {
                input.exact = 3
            }
            input.search = row.kind == .search
            input.under = row.isUnderWords
            input.kept = row.kind == .open || row.bookmarked
            input.place = row.isPlace
            input.engine = row.engine
            input.reader = readable && row.kind == .command(.reader)
            if let leading { input.leading = row.id == leading }
            rows.append(input)
        }
        for row in list { add(row, web: false) }
        for row in suggested { add(row, web: true) }
        var slots = [Int](repeating: 0, count: rows.count)
        let plan = phantom_offer_order(rows, rows.count, list.count, lead ?? -1,
                                       SearchSuggestions.shown, SearchSuggestions.placesFirst, &slots)
        guard plan.changed else { return (list, lead) }
        let ordered = slots.prefix(plan.count).map { $0 < list.count ? list[$0] : suggested[$0 - list.count] }
        return (ordered, plan.lead == -1 ? nil : plan.lead)
    }
}
#endif
