// Appended by phantom-terminal.py to the corresponding pinned SwiftTerm
// files so that private storage stays private to its original type.

// MARK: Terminal
extension Terminal {
    private static let phantomTables: Bool = {
        precondition(MemoryLayout<PackedCell>.stride == MemoryLayout<UInt64>.stride)
        precondition(MemoryLayout<PackedCell>.offset(of: \.rawValue) == 0)
        return phantom_unicode(
            UnicodeWidthData.widthPageIndices, UnicodeWidthData.widthPageIndices.count,
            UnicodeWidthData.packedWidthPages, UnicodeWidthData.packedWidthPages.count,
            UnicodeWidthData.graphemePageIndices, UnicodeWidthData.graphemePageIndices.count,
            UnicodeWidthData.graphemePropertyPages, UnicodeWidthData.graphemePropertyPages.count)
    }()

    /// End only between complete scalars. The streaming parser owns an
    /// incomplete lead, malformed bytes and any cluster that may join.
    private func phantomBatch(_ data: Span<UInt8>, start: Int, pending: [UInt8], offset: Int,
                              previous: UInt32, buffer: Buffer, payload: UInt16,
                              scratch: UnsafeMutableBufferPointer<UInt64>) -> (bytes: Int, last: UInt32, partial: Bool) {
        guard Terminal.phantomTables else { return (0, 0, true) }
        let style = PackedCell.makeUnchecked(
            contentTag: .codepoint, content: 0, styleID: curStyleID, widthState: .narrow,
            isProtected: false, payloadCode: payload,
            semanticContentCode: CellArena.semanticContentCode(for: buffer.semanticContent)).rawValue
        let at = start + max(0, offset - pending.count)
        let batch = data.withUnsafeBufferPointer { input in
            let base = input.baseAddress?.advanced(by: at)
            if offset < pending.count {
                return pending.withUnsafeBufferPointer { prefix in
                    phantom_glyphs(prefix.baseAddress!.advanced(by: offset), prefix.count - offset,
                                   base, input.count - at, previous, charset == nil, style,
                                   scratch.baseAddress, scratch.count)
                }
            }
            return phantom_glyphs(nil, 0, base, input.count - at, previous, charset == nil,
                                  style, scratch.baseAddress, scratch.count)
        }
        guard batch.columns > 0 else { return (0, 0, false) }
        let cells = UnsafeBufferPointer(start: scratch.baseAddress, count: batch.columns)
        let inserted = buffer.insertPhantomCells(cells)
        guard inserted > 0 else { return (0, 0, true) }
        let end = PackedCell(rawValue: cells[inserted - 1])
        let last = end.widthState == .spacerTail ? PackedCell(rawValue: cells[inserted - 2]) : end
        if inserted == batch.columns { return (batch.bytes, last.content, false) }

        // A narrow margin or disabled wrap stopped a run early. The
        // scalar path must see the entire suffix, including the first
        // character that would cross the margin.
        var bytes = 0
        for raw in cells.prefix(inserted) {
            let cell = PackedCell(rawValue: raw)
            if cell.widthState == .spacerTail { continue }
            let code = cell.content
            bytes += code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4
        }
        return (bytes, last.content, true)
    }
}

// MARK: Buffer
extension Buffer {
    /// A borrow of the current row must end before a wrap or a scroll
    /// callback. The regular inserter handles those and protected text.
    func insertStyledRow(_ input: UnsafeBufferPointer<UInt8>,
                         runs: UnsafeBufferPointer<PhantomStyledRun>) -> Int {
        guard allowsBulkInsert, !pendingWrap else { return 0 }
        let x = _x
        let right = marginMode && x <= _marginRight ? _marginRight : _cols - 1
        let room = right - x + 1
        guard x >= 0, runs[0].length <= room else { return 0 }
        let semantic = CellArena.semanticContentCode(for: semanticContent)
        let edit = _lines.withLine(_y + _yBase) { row in
            row.writeStyledRow(input, runs: runs, at: x, room: room, semantic: semantic)
        }
        guard edit.columns > 0 else { return 0 }
        if edit.columns == room {
            _x = right
            pendingWrap = true
        } else {
            _x = x + edit.columns
        }
        return edit.runs
    }

    /// Cursor changes and scroll callbacks remain on the terminal's
    /// parser thread. Rust fits a complete run to each destination row.
    func insertPhantomCells(_ cells: UnsafeBufferPointer<UInt64>) -> Int {
        guard allowsBulkInsert else { return 0 }
        let left = marginMode ? _marginLeft : 0
        let marginRight = marginMode ? _marginRight : _cols - 1
        var used = 0
        while used < cells.count {
            let width = PackedCell(rawValue: cells[used]).widthState == .wide ? 2 : 1
            var right = _x > marginRight ? _cols - 1 : marginRight
            guard right - left + 1 >= width else { break }
            if pendingWrap || _x + width - 1 > right {
                guard wraparound else { break }
                let screenEdge = _x == _cols - 1 && (pendingWrap || cursorRowTextReachesLastColumn())
                pendingWrap = false
                right = marginRight
                wrapCursorToNextLine(screenEdge: screenEdge)
            }
            let room = right - _x + 1
            guard room >= width else { break }
            let row = _lines[_y + _yBase]
            clearTextOverwrittenImagesFromLine(row)
            let written = row.putPhantomCells(cells, from: used, at: _x, room: room)
            guard written > 0 else { break }
            used += written
            if written == room {
                _x = right
                pendingWrap = true
            } else {
                _x += written
            }
        }
        return used
    }

    func getNewLineLengths(wrappedLines: [BufferLine], oldCols: Int, newCols: Int) -> [Int] {
        guard newCols > 0 else { return [] }
        return withExtendedLifetime(wrappedLines) {
            withUnsafeTemporaryAllocation(of: PhantomGridRow.self, capacity: wrappedLines.count) { rows in
                var total = 0
                for i in wrappedLines.indices {
                    let length = getWrappedLineTrimmedLength(wrappedLines, i, oldCols)
                    total += length
                    rows.baseAddress!.advanced(by: i).initialize(to: wrappedLines[i].phantomPrefix(length))
                }
                guard total > 0 else { return [] }
                // Each nonfinal row has at least newCols - 1 cells when
                // the last column would have split a wide glyph.
                let capacity = (total - 1) / max(1, newCols - 1) + 1
                var lengths = [Int](repeating: 0, count: capacity)
                let used = phantom_reflow(rows.baseAddress, rows.count, newCols, &lengths, capacity)
                lengths.removeLast(capacity - used)
                return lengths
            }
        }
    }
}

// MARK: BufferLine
extension BufferLine {
    func writeStyledRow(_ input: UnsafeBufferPointer<UInt8>, runs: UnsafeBufferPointer<PhantomStyledRun>,
                        at x: Int, room: Int, semantic: UInt8) -> PhantomStyledEdit {
        // Clearing an image also updates its owner's counters. Leave that
        // operation and any object releases to SwiftTerm's existing path.
        guard images == nil else { return PhantomStyledEdit() }
        let edit = storage.writeStyledRow(input, runs: runs, at: x, room: room, semantic: semantic)
        if edit.columns > 0 {
            noteWritten(from: x, upTo: x + edit.columns)
            _generation &+= UInt64(edit.writes)
        }
        return edit
    }

    func phantomPrefix(_ length: Int) -> PhantomGridRow {
        storage.phantomPrefix(length)
    }

    func putPhantomCells(_ cells: UnsafeBufferPointer<UInt64>, from start: Int, at x: Int, room: Int) -> Int {
        let written = storage.putPhantomCells(cells, from: start, at: x, room: room)
        if written > 0 {
            noteWritten(from: x, upTo: x + written)
            bump()
        }
        return written
    }
}

// MARK: CellStorage
extension CellStoragePage {
    func writeStyledRow(_ input: UnsafeBufferPointer<UInt8>, runs: UnsafeBufferPointer<PhantomStyledRun>,
                        at x: Int, room: Int, semantic: UInt8) -> PhantomStyledEdit {
        withExtendedLifetime(self) {
            phantom_styled_row(cells.base, count, x, room, semantic, input.baseAddress, input.count,
                               runs.baseAddress, runs.count)
        }
    }

    // These pages use allocated buffers whose addresses remain stable for
    // their lifetime. The reflow caller lends the lines for a single call.
    func phantomPrefix(_ length: Int) -> PhantomGridRow {
        precondition(length >= 0 && length <= count)
        return PhantomGridRow(cells: UnsafeRawPointer(cells.base), count: length)
    }

    func phantomTextEnd(_ limit: Int) -> Int {
        let length = max(0, min(count, limit))
        return phantom_text_end(cells.base, length, arena.raw)
    }

    func putPhantomCells(_ source: UnsafeBufferPointer<UInt64>, from start: Int, at x: Int, room: Int) -> Int {
        precondition(x >= 0 && room >= 0 && room <= count - x)
        precondition(start >= 0 && start < source.count)
        return phantom_put_cells(cells.base, count, x, room, source.baseAddress!.advanced(by: start), source.count - start)
    }
}
