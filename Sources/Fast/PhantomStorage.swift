#if PHANTOM_RUST
import Foundation
import PhantomTabs

enum PhantomStorage {
    private static func flag(_ value: Bool?) -> UInt8 { value.map { $0 ? 2 : 1 } ?? 0 }
    private static func bool(_ value: UInt8) -> Bool? { value == 0 ? nil : value == 2 }

    static func encode(_ shape: Session.Shape) throws -> Data {
        if let data = packed(shape, marks: false) { return data }
        return try JSONEncoder().encode(shape)
    }

    static func keptMarks(_ list: [Session.Entry]) -> Data? {
        packed(Session.Shape(tabs: list, active: 0), marks: true)
    }

    // The change detector borrows the same packed details. Avoid copying
    // local page strings into the temporary buffer for a metadata check.
    private static func packed(_ shape: Session.Shape, marks: Bool) -> Data? {
        var bytes: [UInt8] = []
        var details: [PhantomDetail] = []
        var steps: [PhantomSavedStep] = []
        var items: [PhantomText] = []
        func text(_ input: String?) -> PhantomText {
            guard let input else { return PhantomText() }
            let start = bytes.count
            bytes.append(contentsOf: input.utf8)
            return PhantomText(start: start, length: bytes.count - start, present: true)
        }
        func list(_ strings: [String]) -> PhantomText {
            let start = items.count
            for string in strings { items.append(text(string)) }
            return PhantomText(start: start, length: strings.count, present: true)
        }
        func said(_ message: LiveSaid?) -> PhantomSaid {
            PhantomSaid(text: text(message?.text), loud: message?.loud ?? false, gone: message?.gone ?? false)
        }
        func detail(_ entry: Session.Entry) -> Int {
            guard entry.folder != nil || entry.folderName != nil || entry.folderOpen != nil
                || entry.folderPath != nil || entry.folderSearch != nil || entry.folderToday != nil
                || entry.folderOrdinaryToday != nil || entry.folderLinked != nil || entry.folderLive != nil
                || entry.live != nil || entry.customMark != nil || entry.folderMark != nil || entry.folderColor != nil
            else { return 0 }

            var d = PhantomDetail()
            d.folder = text(entry.folder)
            d.name = text(entry.folderName)
            d.search = text(entry.folderSearch)
            d.custom_mark = text(entry.customMark)
            d.mark = text(entry.folderMark)
            d.color = text(entry.folderColor)
            d.open = flag(entry.folderOpen)
            d.today = flag(entry.folderToday)
            d.ordinary = flag(entry.folderOrdinaryToday)
            d.linked = flag(entry.folderLinked)
            if let path = entry.folderPath {
                d.path = PhantomText(start: steps.count, length: path.count, present: true)
                for step in path {
                    steps.append(PhantomSavedStep(id: text(step.id), name: text(step.name), mark: text(step.mark),
                                                  color: text(step.color), open: flag(step.open)))
                }
            }
            if let feed = entry.folderLive {
                d.feed = PhantomLive(source: text(feed.source), host: text(feed.host), query: text(feed.query),
                                     show: list(feed.show), hidden: list(feed.hidden), days: feed.days ?? 0, has_days: feed.days != nil)
            }
            if let mark = entry.live {
                d.live = PhantomLiveMark(key: text(mark.key), words: text(mark.words?.rawValue), seen: text(mark.seen?.rawValue),
                                         folder: text(mark.folder?.uuidString), said: said(mark.said), heard: said(mark.heard),
                                         came: mark.came?.timeIntervalSinceReferenceDate ?? 0, has_came: mark.came != nil,
                                         yours: flag(mark.yours), moved: flag(mark.moved), news: flag(mark.news))
            }
            details.append(d)
            return details.count
        }

        bytes.reserveCapacity(shape.tabs.count * 96)
        let records = shape.tabs.map { entry in
            PhantomEntry(url: text(marks ? nil : entry.url), title: text(marks ? nil : entry.title), pin: text(entry.pin), name: text(entry.name),
                         id: text(entry.id), home: text(entry.home), home_title: text(marks ? nil : entry.homeTitle), engine: text(entry.engine),
                         detail: detail(entry), seen: entry.seen ?? 0, depth: entry.depth ?? 0, visits: entry.visits ?? 0,
                         has_seen: entry.seen != nil, has_depth: entry.depth != nil, has_visits: entry.visits != nil,
                         kept: flag(entry.kept), shared: flag(entry.shared))
        }
        let pairs = (shape.pairs ?? []).map { PhantomSavedPair(first: $0.first, second: $0.second, share: $0.share) }
        let result = bytes.withUnsafeBufferPointer { data in
            records.withUnsafeBufferPointer { tabs in
                pairs.withUnsafeBufferPointer { splits in
                    details.withUnsafeBufferPointer { extra in
                        steps.withUnsafeBufferPointer { path in
                            items.withUnsafeBufferPointer { names in
                                var view = PhantomSession(data: data.baseAddress, size: data.count,
                                    tabs: tabs.baseAddress, count: tabs.count, pairs: splits.baseAddress, npairs: splits.count,
                                    details: extra.baseAddress, ndetails: extra.count, steps: path.baseAddress, nsteps: path.count,
                                    items: names.baseAddress, nitems: names.count, active: shape.active,
                                    nothing: flag(shape.nothingInFront), has_pairs: shape.pairs != nil)
                                return marks ? phantom_kept_marks(&view) : phantom_encode(&view)
                            }
                        }
                    }
                }
            }
        }
        guard let data = result.data else { return nil }
        defer { phantom_bytes_free(result) }
        return Data(bytes: data, count: result.len)
    }

    /// A nil result asks the original Codable reader to try the whole file.
    /// This includes old encodings and unrecognized enum values. Never
    /// publish a partly decoded row or quarantine based on a fast-path miss.
    static func decode(_ data: Data) -> Session.Shape? {
        var view = PhantomSession()
        guard let owner = data.withUnsafeBytes({ raw in
            phantom_decode(raw.bindMemory(to: UInt8.self).baseAddress, raw.count, &view)
        }) else { return nil }
        defer { phantom_decoded_free(owner) }
        let bytes = UnsafeBufferPointer(start: view.data, count: view.size)
        let details = UnsafeBufferPointer(start: view.details, count: view.ndetails)
        let steps = UnsafeBufferPointer(start: view.steps, count: view.nsteps)
        let items = UnsafeBufferPointer(start: view.items, count: view.nitems)
        func text(_ span: PhantomText) -> String? {
            guard span.present else { return nil }
            return String(decoding: bytes[span.start..<(span.start + span.length)], as: UTF8.self)
        }
        func said(_ value: PhantomSaid) -> LiveSaid? {
            text(value.text).map { LiveSaid(text: $0, loud: value.loud, gone: value.gone) }
        }
        func strings(_ span: PhantomText) -> [String] {
            items[span.start..<(span.start + span.length)].map { text($0)! }
        }
        func restore(_ d: PhantomDetail, into entry: inout Session.Entry) -> Bool {
            entry.folder = text(d.folder)
            entry.folderName = text(d.name)
            entry.folderSearch = text(d.search)
            entry.customMark = text(d.custom_mark)
            entry.folderMark = text(d.mark)
            entry.folderColor = text(d.color)
            entry.folderOpen = bool(d.open)
            entry.folderToday = bool(d.today)
            entry.folderOrdinaryToday = bool(d.ordinary)
            entry.folderLinked = bool(d.linked)
            if d.path.present {
                entry.folderPath = steps[d.path.start..<(d.path.start + d.path.length)].map { step in
                    Session.Step(id: text(step.id)!, name: text(step.name)!, open: bool(step.open), mark: text(step.mark),
                                 color: text(step.color))
                }
            }
            let feed = d.feed
            if let source = text(feed.source) {
                entry.folderLive = Live(source: source, host: text(feed.host)!, show: strings(feed.show), hidden: strings(feed.hidden),
                                        query: text(feed.query), days: feed.has_days ? feed.days : nil)
            }
            let live = d.live
            if let key = text(live.key) {
                let words = text(live.words).flatMap(LiveWords.init(rawValue:))
                let seen = text(live.seen).flatMap(LiveWords.init(rawValue:))
                let folder = text(live.folder).flatMap(UUID.init(uuidString:))
                guard !live.words.present || words != nil, !live.seen.present || seen != nil,
                      !live.folder.present || folder != nil else { return false }
                entry.live = LiveMark(key: key, words: words, seen: seen, folder: folder, yours: bool(live.yours),
                                      moved: bool(live.moved), came: live.has_came ? Date(timeIntervalSinceReferenceDate: live.came) : nil,
                                      said: said(live.said), heard: said(live.heard), news: bool(live.news))
            }
            return true
        }
        var tabs: [Session.Entry] = []
        tabs.reserveCapacity(view.count)
        for row in UnsafeBufferPointer(start: view.tabs, count: view.count) {
            guard let url = text(row.url), let title = text(row.title) else { return nil }
            var entry = Session.Entry(url: url, title: title, pin: text(row.pin), name: text(row.name),
                                      seen: row.has_seen ? row.seen : nil, kept: bool(row.kept), visits: row.has_visits ? row.visits : nil,
                                      id: text(row.id), depth: row.has_depth ? row.depth : nil, home: text(row.home),
                                      homeTitle: text(row.home_title), shared: bool(row.shared), engine: text(row.engine))
            if row.detail != 0, !restore(details[row.detail - 1], into: &entry) { return nil }
            tabs.append(entry)
        }
        let pairs = UnsafeBufferPointer(start: view.pairs, count: view.npairs).map {
            Session.Pair(first: $0.first, second: $0.second, share: $0.share)
        }
        return Session.Shape(tabs: tabs, active: view.active, pairs: view.has_pairs ? pairs : nil, nothingInFront: bool(view.nothing))
    }
}
#endif
