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
