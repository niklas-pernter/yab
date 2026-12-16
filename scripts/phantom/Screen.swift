// Appended by phantom-terminal.py to the hash-checked SwiftTerm files.
// The terminal lock covers the screen, including all borrowed page buffers.

// MARK: CircularList
extension CircularBufferLineList {
    // Move the existing owning references as a permutation. Binding is
    // restored before a blank line replaces a displaced row through ARC.
    func rotateRegion(top: Int, bottom: Int, delta: Int) -> Bool {
        storage.withMemoryRebound(to: UnsafeMutableRawPointer?.self, capacity: capacity) {
            phantom_rotate_lines($0, capacity, startIndex, count, top, bottom, delta)
        }
    }
}

// MARK: CellStorage
extension CellStoragePage {
    var screenPage: PhantomCells { cells }
}

// MARK: BufferLine
extension BufferLine {
    // A mark can collide with a stationary mark during an intermediate
    // step. Keep SwiftTerm's live-origin handling for those rows.
    func movablePage(in arena: CellArena) -> PhantomCells? {
        guard semanticMarks.isEmpty, semanticHardContinuationGroup == nil,
              storage.arena === arena else { return nil }
        return storage.screenPage
    }

    func shiftedColumns(from: Int, through: Int, steps: Int) {
        noteWritten(from: from, upTo: through + 1)
        _generation &+= UInt64(steps)
    }

    func eraseUnprotected(from: Int, to: Int, fill: PackedCell) -> PhantomErased {
        let edit = phantom_erase_protected(storage.screenPage, from, to, fill.rawValue)
        if edit.changes > 0 {
            noteWritten(from: edit.start, upTo: edit.end)
            _generation &+= UInt64(edit.changes)
        }
        return edit
    }
}

// MARK: Terminal
extension Terminal {
    private func advanceScreen(_ b: borrowing Buffer, feed: Bool, returning: Bool = false) {
        let line = phantom_advance_line(screen(b), false, returning)
        if returning { b.x = line.return_x }
        let previous = b.y
        if line.scroll {
            scroll(buffer: b, wrapCause: .none)
        } else if line.y != previous {
            b.y = line.y
            if feed {
                let row = b.lines[b.yBase + b.y]
                if row.isWrapped {
                    row.isWrapped = false
                    updateRange(borrowing: b, startLine: previous, endLine: b.y)
                }
                row.bidiState = _currentBidiState
            }
        }
        if feed && b.pendingWrap { b.pendingWrap = false }
        finishSemanticLineAdvance(buffer: b, movedToNextLine: line.scroll || line.y != previous)
        if feed && lineFeedMode { b.x = line.carriage }
    }

    private func shiftScreen(_ command: UInt8, _ pars: CsiParameters) {
        let b = buffer
        let shift = phantom_line_shift(screen(b), command, pars.isEmpty ? 1 : pars[0], b.hasScrollback)
        if shift.clear_pending { b.pendingWrap = false }
        let edit = command == 0x4c || command == 0x4d
        if shift.delta == 0 {
            if command == 0x4d || shift.clear_pending {
                updateRange(startLine: b.y, endLine: b.scrollBottom)
                refreshScrolledRegion(top: b.scrollTop, bottom: b.scrollBottom, canBlit: true)
            }
            return
        }
        let steps = abs(shift.delta)
        if shift.history {
            // Every row entering history has its own scroll observer,
            // trim decision and potentially a recycled line.
            for _ in 0..<steps { scroll(isWrapped: false) }
            return
        }
        let top = b.yBase + shift.top
        let bottom = b.yBase + shift.bottom
        guard top >= 0, bottom < b.lines.count else { return }
        let fill = edit ? currentEraseBlankCell : PackedCell()
        #if DEBUG
        if command == 0x4c { testingInsertLineIterations &+= steps }
        #endif
        if shift.columns {
            moveColumns(shift, top: top, bottom: bottom, fill: fill)
            selectionsInvalidateForColumnRestrictedScroll(top: top, bottom: bottom, left: shift.left, right: shift.right)
        } else {
            guard b.lines.rotateRegion(top: top, bottom: bottom, delta: shift.delta) else { return }
            let blanks = min(steps, bottom - top + 1)
            let first = shift.delta > 0 ? top : bottom - blanks + 1
            for row in first..<(first + blanks) {
                b.lines[row] = b.getBlankLine(packedBlank: fill)
            }
            // The old splice callbacks visited the suffix. Only its two
            // extrema are needed for the refresh ranges.
            updateRange(startLine: top, endLine: b.lines.count - 1)
            selectionsAdjustForInPlaceScroll(top: top, bottom: bottom, lines: -shift.delta)
            if edit {
                let moved = shift.delta > 0 && steps <= bottom - top ? top + steps : nil
                hardenBidiLineShiftBoundaries(firstChangedRow: top, firstMovedRow: moved, lastChangedRow: bottom)
            }
        }
        if edit {
            updateRange(startLine: b.y, endLine: b.scrollBottom)
        } else {
            if hasKittyPlacements {
                scrollKittyPlacementsInMargins(top: top, bottom: bottom, left: shift.left,
                                               right: shift.right, delta: shift.delta)
            }
            hardenBidiScrollBoundaries(insertedAtTop: shift.delta > 0, count: steps)
        }
        refreshScrolledRegion(top: b.scrollTop, bottom: b.scrollBottom, canBlit: edit)
    }

    private func moveColumns(_ plan: PhantomLineShift, top: Int, bottom: Int, fill: PackedCell) {
        let lines = buffer.lines
        let width = plan.right - plan.left + 1
        let steps = abs(plan.delta)
        for row in top...bottom { repairWideCellsForColumnRestrictedShift(row: row) }
        let copied = withUnsafeTemporaryAllocation(of: PhantomCells.self, capacity: bottom - top + 1) { pages in
            let arena = lines[top].cellArena
            for index in pages.indices {
                guard let page = lines[top + index].movablePage(in: arena) else { return false }
                pages.initializeElement(at: index, to: page)
            }
            return phantom_shift_columns(pages.baseAddress, pages.count, plan.left, width, plan.delta, fill.rawValue)
        }
        if copied {
            for row in top...bottom {
                lines[row].shiftedColumns(from: plan.left, through: plan.right, steps: steps)
            }
            return
        }
        let down = plan.delta > 0
        for _ in 0..<steps {
            for offset in 0..<(bottom - top) {
                let target = down ? bottom - offset : top + offset
                lines[target].copyFrom(lines[target + (down ? -1 : 1)], srcCol: plan.left, dstCol: plan.left, len: width)
            }
            lines[down ? top : bottom].fill(with: fill, atCol: plan.left, len: width)
        }
    }
}
