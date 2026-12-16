// The overlay keeps SwiftTerm's pinned PackedCell conversions and native
// Attribute values. Rust owns identifier assignment and all row allocations.
final class CellArena {
    fileprivate let raw: OpaquePointer
    private var attributes: ContiguousArray<Attribute> = [CharData.defaultAttr]
    let attributeLimit: Int
    let graphemeLimit: Int
    var attributeCount: Int { attributes.count - 1 }
    var graphemeCount: Int { phantom_arena_count(raw) }

    #if DEBUG
    private(set) var snapshotAttributeEntriesCopied = 0
    private(set) var snapshotGraphemeEntriesCopied = 0
    #endif

    init(styleCapacity: Int = Int(UInt16.max), graphemeCapacity: Int = Int(UInt16.max)) {
        attributeLimit = min(max(0, styleCapacity), Int(UInt16.max))
        graphemeLimit = min(max(0, graphemeCapacity), 0x00ff_ffff)
        raw = phantom_arena_new(attributeLimit, graphemeLimit)!
    }

    private init(snapshotOf source: CellArena) {
        attributeLimit = source.attributeLimit
        graphemeLimit = source.graphemeLimit
        raw = phantom_arena_snapshot(source.raw)!
        copyPrefix(from: source)
    }

    deinit { phantom_arena_free(raw) }

    // The parser owns the source lock and the render owner has exclusive
    // access to this snapshot. Keep native attributes independently readable.
    private func copyPrefix(from source: CellArena) {
        if attributes.count < source.attributes.count {
            attributes.append(contentsOf: source.attributes[attributes.count...])
        }
        #if DEBUG
        snapshotAttributeEntriesCopied = attributes.count
        snapshotGraphemeEntriesCopied = graphemeCount
        #endif
    }

    func snapshotCopy() -> CellArena { CellArena(snapshotOf: self) }

    func synchronizeSnapshotPrefix(from source: CellArena) -> Bool {
        guard phantom_arena_sync(raw, source.raw) else { return false }
        copyPrefix(from: source)
        return true
    }

    func preservesEncoding(from source: CellArena) -> Bool {
        phantom_arena_covers(raw, source.raw)
    }

    func intern(attribute: Attribute) -> UInt16? {
        let key = InternedAttributeKey(attribute)
        if key.word0 == 0 && key.word1 == 0 { return 0 }
        let id = phantom_arena_style(raw, key.word0, key.word1)
        guard id >= 0 else { return nil }
        if id == attributes.count { attributes.append(attribute) }
        return UInt16(id)
    }

    func styleRuns(from style: UInt16, first: PhantomParserEvent,
                   input: UnsafeBufferPointer<UInt8>, position: Int,
                   runs: inout [PhantomStyledRun]) -> Int {
        if runs.isEmpty { runs = Array(repeating: PhantomStyledRun(), count: 32) }
        let capacity = runs.count
        return phantom_style_runs(raw, style, first.parameters, first.count, first.colons,
                                  input.baseAddress, input.count, position, &runs, capacity)
    }

    func intern(grapheme scalars: [UInt32]) -> UInt32? {
        let id = scalars.withUnsafeBufferPointer { phantom_arena_intern(raw, $0.baseAddress, $0.count) }
        return id == 0 ? nil : id
    }

    @inline(__always)
    private func withCluster<T>(_ id: UInt32, _ body: (UnsafeBufferPointer<UInt32>) -> T) -> T? {
        withExtendedLifetime(self) {
            let cluster = phantom_arena_cluster(raw, id)
            guard cluster.count > 0 else { return nil }
            return body(UnsafeBufferPointer(start: cluster.values, count: cluster.count))
        }
    }

    func grapheme(for identifier: UInt32) -> [UInt32]? {
        withCluster(identifier) { Array($0) }
    }

    private func clusterText(_ id: UInt32) -> String {
        withCluster(id) { values in
            var text = ""
            for value in values {
                guard let scalar = Unicode.Scalar(value) else { return " " }
                text.unicodeScalars.append(scalar)
            }
            return text
        } ?? " "
    }

    // Insert pinned cell conversions here.
}

// Keep raw subscripting inline for single-cell drawing. The allocation is
// private to the page and is never rebound to a different Swift type.
private extension PhantomCells {
    subscript(index: Int) -> PackedCell {
        get {
            precondition(index >= 0 && index < count)
            return PackedCell(rawValue: base[index])
        }
        nonmutating set {
            precondition(index >= 0 && index < count)
            base[index] = newValue.rawValue
        }
    }
}

final class CellStoragePage {
    fileprivate let cells: PhantomCells
    let arena: CellArena
    var count: Int { cells.count }

    convenience init(count: Int, repeating value: CharData = CharData.Null,
                     arena: CellArena? = nil, styleCapacity: Int = Int(UInt16.max)) {
        let owner = arena ?? CellArena(styleCapacity: styleCapacity)
        guard let packed = owner.pack(value) else {
            preconditionFailure("CellStoragePage cannot encode its fill cell")
        }
        self.init(count: count, repeating: packed, arena: owner)
    }

    init(count: Int, repeating packed: PackedCell, arena: CellArena) {
        precondition(count >= 0)
        self.arena = arena
        cells = phantom_cells_new(PhantomCells(), count, packed.rawValue)
    }

    private init(copying other: CellStoragePage, arena: CellArena, count: Int, fill: UInt64) {
        precondition(count >= 0)
        self.arena = arena
        cells = withExtendedLifetime(other) { phantom_cells_new(other.cells, count, fill) }
    }

    convenience init(copying other: CellStoragePage) {
        self.init(copying: other, arena: other.arena, count: other.count, fill: 0)
    }

    convenience init(copyingPacked other: CellStoragePage, arena: CellArena) {
        precondition(arena.preservesEncoding(from: other.arena))
        self.init(copying: other, arena: arena, count: other.count, fill: 0)
    }

    deinit { phantom_cells_free(cells) }

    func forEachPayloadCode(_ body: (UInt16) -> Void) {
        for i in 0..<count {
            let code = cells[i].payloadCode
            if code != 0 { body(code) }
        }
    }

    // Insert pinned single-cell accessors here.

    func setPackedAsciiRun(_ source: Span<UInt8>, template: UInt64, at destinationStart: Int) {
        precondition(destinationStart >= 0 && source.count <= count - destinationStart)
        source.withUnsafeBufferPointer {
            phantom_ascii_cells(cells.base, count, destinationStart, $0.baseAddress, $0.count, template)
        }
    }

    func packed(_ value: CharData) -> PackedCell {
        guard let packed = arena.pack(value) else { preconditionFailure("Cannot encode cell") }
        return packed
    }

    @discardableResult
    func fill(with value: CharData) -> Bool {
        guard let packed = arena.pack(value) else { return false }
        fill(with: packed)
        return true
    }

    func fill(with packed: PackedCell) { fill(with: packed, in: 0..<count) }

    func fill(with value: CharData, in range: Range<Int>) {
        fill(with: packed(value), in: range)
    }

    func fill(with packed: PackedCell, in range: Range<Int>) {
        precondition(phantom_cells_fill(cells, range.lowerBound, range.count, packed.rawValue))
    }

    func copyCells(from source: CellStoragePage, sourceStart: Int, destinationStart: Int, count: Int) {
        guard count > 0 else { return }
        if source.arena === arena {
            copyWords(source, sourceStart, destinationStart, count)
        } else {
            // Different terminals assign different style and grapheme IDs.
            for i in 0..<count {
                setCell(source.cell(at: sourceStart + i), at: destinationStart + i)
            }
        }
    }

    func copyPackedCells(from source: CellStoragePage, sourceStart: Int, destinationStart: Int, count: Int) {
        guard count > 0 else { return }
        precondition(arena.preservesEncoding(from: source.arena))
        copyWords(source, sourceStart, destinationStart, count)
    }

    private func copyWords(_ source: CellStoragePage, _ from: Int, _ to: Int, _ length: Int) {
        withExtendedLifetime(source) {
            precondition(phantom_cells_copy(cells, to, source.cells, from, length))
        }
    }

    func resized(to newCount: Int, fill value: CharData) -> CellStoragePage {
        resized(to: newCount, fill: packed(value))
    }

    func resized(to newCount: Int, fill packedFill: PackedCell) -> CellStoragePage {
        CellStoragePage(copying: self, arena: arena, count: newCount, fill: packedFill.rawValue)
    }

    func rehomed(to newArena: CellArena) -> CellStoragePage {
        if newArena === arena { return CellStoragePage(copying: self) }
        let result = CellStoragePage(count: count, arena: newArena)
        result.copyCells(from: self, sourceStart: 0, destinationStart: 0, count: count)
        return result
    }

    func hasAnyContent() -> Bool { phantom_cells_any(cells, arena.raw) }

    func repairWideSeam(at x: Int) -> Bool { phantom_cells_seam(cells, x) }

    func shift(at pos: Int, by n: Int, margin: Int, fill: PackedCell, insert: Bool) -> Int {
        phantom_cells_shift(cells, pos, n, margin, fill.rawValue, insert)
    }

    // Insert pinned diagnostics here.
}
