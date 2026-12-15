#if PHANTOM_RUST
import PhantomTabs

enum PhantomFilters {
    static func render(_ texts: [String], trusted: Set<Int> = [], perList: Int = Filters.perList,
                       cap: Int = Filters.cap) -> Filters.Rendered? {
        var bytes = [UInt8]()
        bytes.reserveCapacity(texts.reduce(0) { $0 + $1.utf8.count })
        let sources = texts.enumerated().map { index, text in
            bytes.append(contentsOf: text.utf8)
            return PhantomFilterSource(end: bytes.count, trusted: trusted.contains(index))
        }
        // Keep one parser for skip syntax. It runs only for candidate lines.
        let isSkip: PhantomIsSkip = { pointer, count in
            let line = String(decoding: UnsafeBufferPointer(start: pointer, count: count), as: UTF8.self)
            return Filters.skipParts(line) != nil
        }
        var view = PhantomFilterResult()
        guard perList > 0, cap >= 0,
              let owner = phantom_compile_filters(bytes, bytes.count, sources, sources.count, perList, cap, isSkip, &view)
        else { return nil }
        defer { phantom_filters_free(owner) }
        let data = UnsafeBufferPointer(start: view.data, count: view.size)
        func copy(_ span: PhantomText) -> String {
            String(decoding: data[span.start..<(span.start + span.length)], as: UTF8.self)
        }
        let lists = UnsafeBufferPointer(start: view.lists, count: view.count).map(copy)
        let split = view.valid ? Filters.Split(lists: lists, left: view.left, hiding: view.hiding) : nil
        var seen = Set<Filters.Skip>()
        let skips = copy(view.skips).split(separator: "\n").compactMap { line -> Filters.Skip? in
            guard let skip = Filters.skipRule(String(line)), seen.insert(skip).inserted else { return nil }
            return skip
        }
        return Filters.Rendered(split: split, rules: view.rules, exceptions: view.exceptions,
                                skipped: view.skipped, hidingSites: copy(view.sites), skips: skips)
    }
}
#endif
