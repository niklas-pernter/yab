#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// One search of the current, already eligible destinations. Execution
/// still resolves the live ID again, so moving or removing a folder cannot
/// leave an old action available to the next field update.
@MainActor
struct PhantomTargetSearch {
    private let targets: [MenuCommandTarget]
    let hits: [PhantomTargetHit]

    init(_ targets: [MenuCommandTarget], matching text: String) {
        self.targets = targets
        hits = Self.search(targets, text)
    }

    var exact: MenuCommandTarget? {
        hits.first { $0.score == 4 }.map { targets[$0.slot] }
    }

    var project: MenuCommandTarget? {
        hits.first { $0.score >= 2 && targets[$0.slot].operation == .openChatProject }
            .map { targets[$0.slot] }
    }

    func append(to rows: inout [(Suggestion, Double)]) {
        rows.reserveCapacity(rows.count + hits.count)
        for hit in hits { rows.append((targets[hit.slot].offer, hit.score)) }
    }

    private static func search(_ targets: [MenuCommandTarget], _ text: String) -> [PhantomTargetHit] {
        guard !targets.isEmpty else { return [] }
        func native() -> [PhantomTargetHit] {
            targets.enumerated().compactMap { index, target in
                target.score(text).map { PhantomTargetHit(slot: index, score: $0) }
            }
        }
        let needle = text.trimmingCharacters(in: .whitespaces).lowercased()
        guard PhantomField.supports(needle) else { return native() }
        // One-letter aliases can be exact. Only the partial scorer has
        // the two-character minimum.
        let typed: [UInt8] = needle.count < 2 ? [] : Array(needle.utf8)
        let exact = Array(Command.normalizedName(text).utf8)
        var bytes: [UInt8] = []
        var names: [PhantomTargetName] = []
        names.reserveCapacity(targets.count)
        func add(_ name: String, last: Bool) {
            bytes.append(contentsOf: name.utf8)
            names.append(PhantomTargetName(end: bytes.count, last: last))
            bytes.append(32)
        }
        for target in targets {
            add(target.title, last: target.aliases.isEmpty)
            for (i, alias) in target.aliases.enumerated() { add(alias, last: i + 1 == target.aliases.count) }
        }
        var out = [PhantomTargetHit](repeating: PhantomTargetHit(), count: targets.count)
        let length = bytes.count
        let count = phantom_target_search(&bytes, length, names, names.count, typed, typed.count,
                                          exact, exact.count, &out, targets.count)
        guard (0...targets.count).contains(count) else { return native() }
        // A Unicode destination stays in place among the other hits.
        // Swift supplies its own grapheme boundaries and canonical equality.
        var used = 0
        for index in 0..<count {
            var hit = out[index]
            if hit.score < 0 {
                guard let score = targets[hit.slot].score(text) else { continue }
                hit.score = score
            }
            out[used] = hit
            used += 1
        }
        out.removeLast(targets.count - used)
        return out
    }
}
#endif
