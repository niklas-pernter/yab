#if PHANTOM_RUST
import Foundation
import PhantomTabs

enum PhantomStorage {
    static func encode(_ shape: Session.Shape) throws -> Data {
        let fallback = JSONEncoder()
        var bytes: [UInt8] = []
        func text(_ input: String?) -> PhantomText {
            guard let input else { return PhantomText() }
            let start = bytes.count
            bytes.append(contentsOf: input.utf8)
            return PhantomText(start: start, length: bytes.count - start, present: true)
        }
        func flag(_ value: Bool?) -> UInt8 { value.map { $0 ? 2 : 1 } ?? 0 }

        var records: [PhantomEntry] = []
        records.reserveCapacity(shape.tabs.count)
        for entry in shape.tabs {
            var record = PhantomEntry()
            // Keep nested, evolving folder and live schemas with Codable.
            if entry.folder != nil || entry.folderName != nil || entry.folderOpen != nil
                || entry.folderPath != nil || entry.folderSearch != nil || entry.folderToday != nil
                || entry.folderOrdinaryToday != nil || entry.folderLinked != nil || entry.folderLive != nil
                || entry.live != nil || entry.customMark != nil || entry.folderMark != nil || entry.folderColor != nil {
                let raw = try fallback.encode(entry)
                record.raw = PhantomText(start: bytes.count, length: raw.count, present: true)
                bytes.append(contentsOf: raw)
            } else {
                record.url = text(entry.url)
                record.title = text(entry.title)
                record.pin = text(entry.pin)
                record.name = text(entry.name)
                record.id = text(entry.id)
                record.home = text(entry.home)
                record.home_title = text(entry.homeTitle)
                record.engine = text(entry.engine)
                record.seen = entry.seen ?? 0
                record.has_seen = entry.seen != nil
                record.depth = entry.depth ?? 0
                record.has_depth = entry.depth != nil
                record.visits = entry.visits ?? 0
                record.has_visits = entry.visits != nil
                record.kept = flag(entry.kept)
                record.shared = flag(entry.shared)
            }
            records.append(record)
        }
        let pairs = (shape.pairs ?? []).map { PhantomSavedPair(first: $0.first, second: $0.second, share: $0.share) }
        let result = phantom_encode(bytes, bytes.count, records, records.count, shape.active,
                                    flag(shape.nothingInFront), pairs, pairs.count, shape.pairs != nil)
        guard let data = result.data else { return try fallback.encode(shape) }
        defer { phantom_bytes_free(result) }
        return Data(bytes: data, count: result.len)
    }
}
#endif
