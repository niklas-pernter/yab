// Appended to SwiftTerm's pinned files. Keep each borrow inside the
// lifetime of the row, including while the snapshot is being drawn.

// MARK: CellStorage
extension CellStoragePage {
    func hasSameCells(as other: CellStoragePage) -> Bool {
        withExtendedLifetime((self, other)) { phantom_same_row(cells, other.cells) }
    }

    func rowFeatures(_ cols: Int, columns: inout [Int]) -> PhantomRowFeatures {
        precondition(cols >= 0 && cols <= columns.count)
        return withExtendedLifetime(self) {
            phantom_row_features(cells, arena.raw, cols, &columns)
        }
    }

    func rowText(from start: Int, to end: Int, trim: Bool, skipWide: Bool, spaces: Bool) -> String {
        let limit = end == -1 ? count : min(end, count)
        guard start >= 0, start < limit else { return "" }
        return withExtendedLifetime(self) {
            // Most rows fit in one pass. A cluster can contain arbitrarily
            // many scalars, so ask for the exact size if that was too small.
            var capacity = limit - start
            while true {
                var needed = 0
                let text = String(unsafeUninitializedCapacity: capacity) { buffer in
                    needed = phantom_row_utf8(cells, arena.raw, start, limit, trim, skipWide, spaces,
                                              buffer.baseAddress, buffer.count)
                    return needed <= buffer.count ? needed : 0
                }
                if needed <= capacity { return text }
                capacity = needed
            }
        }
    }

    func paintSpans(_ cols: Int, _ edges: [Int], bytes: inout [UInt8], lengths: inout [Int]) -> Bool {
        withExtendedLifetime(self) {
            phantom_paint_spans(cells, cols, edges, edges.count, &bytes, &lengths)
        }
    }
}

// MARK: BufferLine
extension BufferLine {
    func matchesSnapshot(_ other: BufferLine) -> Bool {
        wrapCause == other.wrapCause && renderMode == other.renderMode && bidiState == other.bidiState &&
        usedStart == other.usedStart && usedLength == other.usedLength &&
        tailBlankCell.rawValue == other.tailBlankCell.rawValue && storage.hasSameCells(as: other.storage)
    }

    func rowFeatures(_ cols: Int, columns: inout [Int]) -> PhantomRowFeatures {
        storage.rowFeatures(cols, columns: &columns)
    }

    func displayText(trim: Bool, from start: Int = 0, to end: Int = -1) -> String {
        storage.rowText(from: start, to: end, trim: trim, skipWide: true, spaces: true)
    }

    func paintSpans(_ cols: Int, _ edges: [Int], bytes: inout [UInt8], lengths: inout [Int]) -> Bool {
        storage.paintSpans(cols, edges, bytes: &bytes, lengths: &lengths)
    }
}

// MARK: Apple/SnapshotTextBuilder
#if os(macOS)
/// A row is borrowed only during the FFI call. A run never crosses a
/// selection, search match or hovered link boundary. Native rendering
/// still chooses the attributes for its first column.
private final class PhantomPaintRow {
    var bytes: [UInt8] = []
    var lengths: [Int] = []
    private var edges: [Int] = []
    private(set) var plain = false

    func prepare(_ line: BufferLine, _ row: Int, _ context: SnapshotRenderContext,
                 _ selection: Range<Int>?, _ matches: [Range<Int>]) -> PhantomPaintRow? {
        let cols = context.cols
        guard cols > 0, cols <= line.count else { return nil }
        edges.removeAll(keepingCapacity: true)
        func split(_ range: Range<Int>) {
            if range.lowerBound > 0 && range.lowerBound < cols { edges.append(range.lowerBound) }
            if range.upperBound > 0 && range.upperBound < cols { edges.append(range.upperBound) }
        }
        if let selection { split(selection) }
        for match in matches { split(match) }
        if let links = context.linkHighlightRange {
            for link in links where link.row == row { split(link.range) }
        }
        if bytes.count != cols { bytes = [UInt8](repeating: 0, count: cols) }
        if lengths.count != cols { lengths = [Int](repeating: 0, count: cols) }
        plain = line.paintSpans(cols, edges, bytes: &bytes, lengths: &lengths)
        return self
    }

    func append(_ col: Int, hidden: Bool, to text: inout String, lengths units: inout PhantomCellLengths) -> Int {
        let n = lengths[col]
        guard n > 1 else { return 0 }
        let run = hidden ? String(repeating: " ", count: n) : String(decoding: bytes[col..<(col + n)], as: UTF8.self)
        if text.isEmpty { text = run } else { text.append(contentsOf: run) }
        units.appendASCII(n)
        return n
    }
}
#endif
