// Appended to the hash-checked SwiftTerm files while the native terminal owns
// the row references and their attachments. All borrowed pages stay under its lock.

// MARK: CircularList
extension CircularBufferLineList {
    @inline(__always)
    func recycleForScroll(_ ring: PhantomRing, owner: borrowing Buffer, fill: PackedCell,
                          wrap: BufferLine.WrapCause, bidi: BidiPresentationState) {
        startIndex = ring.head
        let images = Self.borrowSlot(&storage[ring.slot]) { line in
            line.recycle(with: fill, wrapCause: wrap, bidiState: bidi)
        }
        if isLive { owner.lineWillRecycle(hadImages: images) }
    }

    @inline(__always)
    func appendForScroll(_ ring: PhantomRing, line: BufferLine, insertAt: Int? = nil) {
        if isLive { owner.lineAttached(line) }
        storage[ring.slot] = line
        startIndex = ring.head
        count = ring.count
        if let insertAt {
            // The new row is already in the ring. Slide the fixed footer
            // over by one as a permutation of owning references.
            precondition(rotateRegion(top: insertAt, bottom: count - 1, delta: 1))
        } else if isLive {
            owner.lineDidPush(hasImages: line.images != nil)
        }
    }

    func markPayloads(into bits: UnsafeMutableBufferPointer<UInt64>) {
        // The original collector visits every allocated slot, even those
        // outside the live prefix after a trim. Do not copy the entire ring.
        precondition(bits.count == 1024)
        withUnsafeTemporaryAllocation(of: PhantomCells.self, capacity: 128) { batch in
            var n = 0
            for i in 0..<capacity {
                guard let line = storage[i] else { continue }
                batch.initializeElement(at: n, to: line.payloadPage)
                n += 1
                if n == batch.count {
                    phantom_mark_payloads(batch.baseAddress, n, bits.baseAddress)
                    n = 0
                }
            }
            if n != 0 { phantom_mark_payloads(batch.baseAddress, n, bits.baseAddress) }
        }
    }
}

// MARK: BufferLine
extension BufferLine {
    var payloadPage: PhantomCells { storage.screenPage }
}

// MARK: Terminal
extension Terminal {
    // Ground-state print events borrow their entire input. For a leading
    // SGR, the parser has already consumed the command and lends its args.
    final func printRichTail(_ event: PhantomParserEvent, input: UnsafeBufferPointer<UInt8>,
                             position: inout Int) -> Bool {
        let b = _buffer
        guard b.y == _rows - 1, b.x == 0 else { return false }
        var start = position
        if event.action == PhantomPrint {
            guard event.count > 0, let runs = event.runs else { return false }
            let first = runs[0]
            // Prefer the existing descriptor-only path for plain logs.
            if first.ending == 1 || (first.ending == 0 && position == input.count) { return false }
            if first.ending == 2, event.count > 1, first.length == first.ascii,
               runs[1].ending == 2, runs[1].length == runs[1].ascii { return false }
            start -= event.length
        }
        guard input.count - start >= 4 else { return false }
        let batch = printTail(b, runs: UnsafeBufferPointer(start: nil, count: 0),
                              input: UnsafeBufferPointer(rebasing: input[start...]), rich: event)
        guard batch.rows > 0 else { return false }
        position = start + batch.bytes
        return true
    }

    /// CRLF output at the bottom of the normal screen. No scroll delegate
    /// can run until parseDepth drops to zero. Swift owns the ring's row
    /// objects, Rust plans the changes and fills the resulting cell pages.
    private func printTail(_ b: borrowing Buffer, runs: UnsafeBufferPointer<PhantomPrintRun>,
                           input: UnsafeBufferPointer<UInt8>, rich: PhantomParserEvent? = nil) -> (rows: Int, bytes: Int) {
        guard runs.count >= 2 || rich != nil, !marginMode, b.cols == _cols, b.x == 0, !b.pendingWrap, b.y == _rows - 1,
              b.scrollTop == 0, b.scrollBottom == b.y, b.hasScrollback, parseDepth > 0,
              !userScrolling, !hasKittyPlacements, activeSelectionCount == 0,
              b.allowsBulkInsert, charset == nil, activeHyperlink == nil,
              readingBuffer.putbackBuffer.isEmpty, b.cellArena === cellArena else { return (0, 0) }
        switch b.semanticInput {
        case .idle, .submitted: break
        default: return (0, 0)
        }
        let lines = b.lines
        let state = PhantomScrollState(head: lines.getStartIndex(), count: lines.count, capacity: lines.maxLength,
                                       base: b.yBase, display: b.yDisp, history: true, reading: false,
                                       selecting: false, images: false)
        let semantic = CellArena.semanticContentCode(for: b.semanticContent)
        guard semantic < 7 else { return (0, 0) }
        let capacity = rich == nil ? runs.count : 32
        return withUnsafeTemporaryAllocation(of: PhantomTailRow.self, capacity: capacity) { feeds in
            feeds.initialize(repeating: PhantomTailRow())
            let batch: PhantomOutput?
            let n: Int
            if let rich {
                guard Terminal.phantomTables else { return (0, 0) }
                let sgr = rich.action == PhantomControl
                let pen = PhantomPen(colons: sgr ? rich.colons : parser._parsColonMask,
                                     style: curStyleID, semantic: semantic)
                let result = phantom_output_plan(cellArena.raw, state, _cols, _rows, pen,
                                                 sgr ? rich.parameters : nil, sgr ? rich.count : 0,
                                                 input.baseAddress, input.count, feeds.baseAddress, capacity)
                n = result.rows
                batch = result
            } else {
                n = phantom_tail_plan(state, _cols, _rows, runs.baseAddress, runs.count, feeds.baseAddress)
                batch = nil
            }
            guard n >= 2 else { return (0, 0) }
            // At resize boundaries the oldest history rows can still have
            // their former width. Check every reused destination before
            // changing the first ring slot. The last feed leaves a blank.
            let first = lines[lines.count - 1]
            guard first.count >= _cols, first.cellArena === cellArena else { return (0, 0) }
            let reused = max(0, n - 1 - (state.capacity - state.count))
            for i in 0..<reused {
                let row = lines[i]
                guard row.count >= _cols, row.cellArena === cellArena else { return (0, 0) }
            }
            return withUnsafeTemporaryAllocation(of: PhantomCells.self, capacity: n) { pages in
                var recycled = 0
                var expected = 0
                for i in 0..<n {
                    let line = lines[lines.count - 1]
                    let length = feeds[i].columns
                    pages.initializeElement(at: i, to: line.erasePage)
                    if length > 0 {
                        b.clearTextOverwrittenImagesFromLine(line)
                        line.shiftedColumns(from: 0, through: length - 1, steps: feeds[i].writes)
                    }
                    expected += length + 2
                    let plan = feeds[i].feed
                    if plan.recycle {
                        lines.recycleForScroll(plan.ring, owner: b, fill: currentEraseBlankCell,
                                               wrap: .none, bidi: _currentBidiState)
                        recycled += 1
                    } else {
                        let blank = b.getBlankLine(packedBlank: currentEraseBlankCell, isWrapped: false,
                                                   bidiState: _currentBidiState)
                        lines.appendForScroll(plan.ring, line: blank)
                    }
                }
                let used: Int
                if let batch {
                    precondition(phantom_output_write(cellArena.raw, pages.baseAddress, feeds.baseAddress, n))
                    applyOutputPen(batch.pen)
                    used = batch.bytes
                } else {
                    used = phantom_tail_write(pages.baseAddress, runs.baseAddress, n,
                                              input.baseAddress, input.count, curStyleID, semantic)
                    precondition(used == expected)
                }
                b.yBase = feeds[n - 1].feed.base
                b.yDisp = b.yBase
                if recycled > 0 {
                    b.linesTop += recycled
                    updateRange(borrowing: b, startLine: 0, endLine: _rows - 1, scrolling: true)
                }
                cursorStartsNewGrapheme = true
                recordScrollNotification()
                return (n, used)
            }
        }
    }

    // The ordinary output stream can advance and resolve the ring in a
    // single call. Only this caller knows whether native observers need
    // the full path. Soft wraps and explicit scroll commands use scroll().
    private func advanceScreen(_ b: borrowing Buffer, feed: Bool, returning: Bool = false) {
        if !marginMode, b.hasScrollback, b.y == b.scrollBottom,
           activeSelectionCount == 0, !hasKittyPlacements, !userScrolling,
           advanceTail(b, lines: b.lines, returning: returning) {
            if feed && b.pendingWrap { b.pendingWrap = false }
            finishSemanticLineAdvance(buffer: b, movedToNextLine: true)
            if feed && lineFeedMode { b.x = 0 }
            return
        }
        advanceRegion(b, feed: feed, returning: returning)
    }

    @inline(never)
    private func advanceTail(_ b: borrowing Buffer, lines: borrowing CircularBufferLineList,
                             returning: Bool) -> Bool {
        let plan = phantom_scroll_feed(lines.getStartIndex(), lines.count, lines.maxLength,
                                       b.yBase, b.y, _rows, b.scrollTop, b.scrollBottom)
        guard plan.ring.count > 0 else { return false }
        if returning { b.x = 0 }
        if plan.recycle {
            lines.recycleForScroll(plan.ring, owner: b, fill: currentEraseBlankCell,
                                   wrap: .none, bidi: _currentBidiState)
            b.linesTop += 1
            b.yDisp = plan.base
            updateRange(borrowing: b, startLine: 0, endLine: _rows - 1, scrolling: true)
        } else {
            let line = b.getBlankLine(packedBlank: currentEraseBlankCell, isWrapped: false,
                                      bidiState: _currentBidiState)
            lines.appendForScroll(plan.ring, line: line)
            b.yBase = plan.base
            b.yDisp = plan.base
        }
        recordScrollNotification()
        return true
    }

    @inline(never)
    private func scroll(buffer: borrowing Buffer, lines: borrowing CircularBufferLineList,
                        wrapCause: BufferLine.WrapCause) {
        let state = PhantomScrollState(head: lines.getStartIndex(), count: lines.count, capacity: lines.maxLength,
                                       base: buffer.yBase, display: buffer.yDisp, history: buffer.hasScrollback,
                                       reading: userScrolling, selecting: activeSelectionCount != 0, images: hasKittyPlacements)
        let s = screen(buffer)
        let plan = phantom_scroll(s, state)
        guard plan.action != 0 else { return }
        let bidi = wrapCause == .none ? _currentBidiState : lines[plan.bottom].bidiState
        let fill = currentEraseBlankCell
        switch plan.action {
        case 1:
            lines.recycleForScroll(plan.ring, owner: buffer, fill: fill, wrap: wrapCause, bidi: bidi)
        case 2, 3:
            let line = buffer.getBlankLine(packedBlank: fill, isWrapped: wrapCause != .none, bidiState: bidi)
            if wrapCause == .screenEdge { line.markScreenEdgeWrap() }
            lines.appendForScroll(plan.ring, line: line, insertAt: plan.action == 3 ? plan.insert : nil)
            if plan.action == 3 {
                // Old splice marked each moved row, including the virtual
                // last slot before trimming. The damage is one interval.
                updateRange(borrowing: buffer, startLine: plan.bottom + 1, endLine: state.count)
            }
        case 4:
            guard lines.shiftUpAndRecycle(owner: buffer, top: plan.top, bottom: plan.bottom,
                                         clearCell: fill, wrapCause: wrapCause, bidiState: bidi) else { return }
            if state.selecting {
                selectionsAdjustForInPlaceScroll(top: plan.top, bottom: plan.bottom, lines: 1)
            }
        case 5:
            // With horizontal margins, copy only the columns in the pane.
            // The native row owns its prompt anchors and bidirectional state.
            let width = s.right - s.left + 1
            for i in plan.top...plan.bottom {
                let line = lines[i]
                if i < plan.bottom {
                    let next = lines[i + 1]
                    line.copyFrom(next, srcCol: s.left, dstCol: s.left, len: width)
                    line.isWrapped = false
                    line.bidiState = next.bidiState
                } else {
                    line.fill(with: fill, atCol: s.left, len: width)
                    line.isWrapped = false
                    line.bidiState = _currentBidiState
                }
                buffer.clearImagesFromLine(at: i)
                line.renderMode = .single
            }
            selectionsInvalidateForColumnRestrictedScroll(top: plan.top, bottom: plan.bottom,
                                                          left: s.left, right: s.right)
        default: preconditionFailure("Unknown scroll action")
        }

        if plan.advance { buffer.linesTop += 1 }
        if plan.trimmed && state.selecting {
            selectionsAdjustForInPlaceScroll(top: 0, bottom: lines.count - 1, lines: 1)
        }
        if plan.base != state.base { buffer.yBase = plan.base }
        buffer.yDisp = plan.display
        if plan.refresh {
            updateRange(borrowing: buffer, startLine: 0, endLine: s.rows - 1, scrolling: true)
        }
        if state.images {
            if plan.trimmed {
                trimKittyPlacementRows()
            } else if plan.action == 4 || plan.action == 5 {
                scrollKittyPlacementsInMargins(top: plan.top, bottom: plan.bottom,
                                               left: s.margins ? s.left : 0, right: s.margins ? s.right : s.cols - 1,
                                               delta: -1)
            }
        }
        recordScrollNotification()
    }
}
