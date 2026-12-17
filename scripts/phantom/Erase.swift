// Appended to the pinned SwiftTerm files. The terminal lock holds the
// lines and their cell allocations stable for the duration of each call.

// MARK: BufferLine
extension BufferLine {
    var erasePage: PhantomCells { storage.screenPage }

    @inline(__always)
    func recordErase(_ edit: PhantomErased) {
        noteWritten(from: edit.start, upTo: edit.end)
        _generation &+= UInt64(edit.changes)
    }

    func paintRectangle(_ left: Int, width: Int, fill: PackedCell) {
        if phantom_cells_fill(erasePage, left, width, fill.rawValue) {
            shiftedColumns(from: left, through: left + width - 1, steps: width)
        }
    }

    func copyRectangle(from source: BufferLine, area: PhantomRectangle) {
        if phantom_cells_copy(erasePage, area.target_x, source.erasePage, area.left, area.width) {
            shiftedColumns(from: area.target_x, through: area.target_x + area.width - 1, steps: area.width)
        }
    }
}

// MARK: CsiParameters
extension CsiParameters {
    func copyArea(_ screen: PhantomScreen) -> PhantomRectangle {
        phantom_rectangle_copy(screen, base, count)
    }
}

// MARK: Terminal
extension Terminal {
    /// Claim only redraws that can complete under one row borrow. Callbacks,
    /// pending scalars, special modes and wraps keep their ordinary ordering.
    final func redraw(_ event: PhantomParserEvent, input: UnsafeBufferPointer<UInt8>,
                      position: inout Int) -> Bool {
        guard event.length == 0, event.colons == 0, event.count <= 2, position < input.count else { return false }
        switch event.code {
        case 67, 71, 72, 75, 88: break // CUF, CHA, CUP, EL, ECH
        case 68 where !reverseWrapActive: break
        default: return false
        }
        let next = input[position]
        if next == 27 {
            guard position + 2 < input.count, input[position + 1] == 91 else { return false }
            let final = input[position + 2]
            guard final == 75 || final == 88 || final == 109 || final == 59 || (48...57).contains(final) else { return false }
        } else if next < 32 {
            return false
        }
        guard !marginMode, charset == nil, activeHyperlink == nil,
              characterProtectionMode != .iso, readingBuffer.putbackBuffer.isEmpty else { return false }
        let b = _buffer
        guard b.allowsBulkInsert, b.cellArena === cellArena else { return false }
        let p = event.count > 0 ? event.parameters[0] : 0
        let q = event.count > 1 ? event.parameters[1] : 0
        let old = b.y
        let y = event.code == 72 ? min((originMode ? b.scrollTop : 0) + max(p, 1) - 1,
                                      originMode ? b.scrollBottom : _rows - 1) : old
        let index = y + b.yBase
        guard index >= 0, index < b.lines.count else { return false }
        let line = b.lines[index]
        guard line.images == nil, line.cellArena === cellArena else { return false }
        guard Terminal.phantomTables else { return false }
        let pen = PhantomPen(colons: parser._parsColonMask, style: curStyleID,
                             semantic: CellArena.semanticContentCode(for: b.semanticContent))
        let result = phantom_redraw(line.erasePage, screen(b), y, UInt8(event.code), p, q,
                                    currentEraseBlankCell.rawValue, cellArena.raw, pen,
                                    input.baseAddress!.advanced(by: position), input.count - position)
        guard result.consumed != 0 else { return false }
        applyOutputPen(result.pen)
        line.recordErase(result.edit)
        if result.edit.edge { b.resetScreenEdgeWrap(after: index) }
        if event.code == 72 {
            updateRange(borrowing: b, old)
            b.y = y
        }
        if event.code == 72 || result.edit.refresh { updateRange(borrowing: b, y) }
        b.x = result.x
        b.pendingWrap = result.pending
        cursorStartsNewGrapheme = false
        position += result.consumed
        return true
    }

    @inline(__always)
    private func eraseLine(_ b: borrowing Buffer, _ command: UInt8, _ pars: CsiParameters, _ collect: cstring) {
        b.pendingWrap = false
        let y = b.y, index = b.yBase + y
        let dec = command == 0x4b && collect.count == 1 && collect[0] == 63
        // Borrow the existing ring slot only while mutating this row.
        // Release the borrow before inspecting the next row's wrap mark.
        let edit = b.lines.withLine(index) { line in
            let change = phantom_erase_line(line.erasePage, _cols, b.x, command, pars.isEmpty ? 0 : pars[0],
                                            characterProtectionMode == .iso, dec, currentEraseBlankCell.rawValue)
            if change.changes > 0 {
                b.clearTextOverwrittenImagesFromLine(line)
                line.recordErase(change)
            }
            return change
        }
        if edit.edge { b.resetScreenEdgeWrap(after: index) }
        if edit.refresh { updateRange(borrowing: b, y) }
    }

    private func eraseDisplay(_ mode: Int, iso: Bool, dec: Bool, kitty: Bool) {
        let b = buffer
        let lines = b.lines
        let base = b.yBase
        let plan = phantom_erase_plan(screen(b), mode, iso, dec, lines.count, base, b.yDisp)
        if plan.trim > 0 {
            styleReclamationRetryBytes = 0
            lines.trimStart(count: plan.trim)
            b.linesTop = 0
            b.yBase = plan.base
            b.yDisp = plan.shown
        }
        guard plan.first < plan.end else { return }
        let fill = currentEraseBlankCell.rawValue
        // Preserve row visitation order for wrap, image and bidi metadata.
        // A large screen never allocates scratch proportional to its height.
        let limit = min(64, plan.end - plan.first)
        withUnsafeTemporaryAllocation(of: PhantomEraseRow.self, capacity: limit) { batch in
            var done = 0
            while done < plan.end - plan.first {
                let count = min(limit, plan.end - plan.first - done)
                let first = plan.reverse ? plan.end - done - count : plan.first + done
                for i in 0..<count {
                    batch.initializeElement(at: i, to: PhantomEraseRow(page: lines[base + first + i].erasePage,
                                                                       edit: PhantomErased()))
                }
                guard phantom_erase_rows(plan, batch.baseAddress, count, first, fill) else { return }
                for offset in 0..<count {
                    let i = plan.reverse ? count - 1 - offset : offset
                    let edit = batch[i].edit
                    guard edit.changes > 0 else { continue }
                    let index = base + first + i
                    let line = lines[index]
                    b.clearTextOverwrittenImagesFromLine(line)
                    line.recordErase(edit)
                    if edit.wrap { line.isWrapped = false }
                    if edit.edge { b.resetScreenEdgeWrap(after: index) }
                    if edit.following { lines[index + 1].isWrapped = false }
                    if edit.mode {
                        line.renderMode = .single
                        line.bidiState = currentBidiState
                    }
                }
                done += count
            }
        }
        updateRange(borrowing: b, startLine: plan.first, endLine: plan.end - 1)
        if kitty && plan.mode == 2 && !plan.selective { clearAllKittyImages() }
    }

    private func copyScreenArea(_ pars: CsiParameters) {
        let b = buffer
        let area = pars.copyArea(screen(b))
        guard area.width > 0, area.height > 0 else { return }
        for offset in 0..<area.height {
            let i = area.reverse ? area.height - 1 - offset : offset
            let from = b.lines[b.yBase + area.top + i]
            b.lines[b.yBase + area.target_y + i].copyRectangle(from: from, area: area)
        }
    }

    private func clearScreenArea(_ pars: CsiParameters) {
        guard let (top, left, bottom, right) = getRectangleFromRequest(pars[0...]) else { return }
        let iso = characterProtectionMode == .iso
        let b = buffer
        for y in top...bottom {
            let line = b.lines[b.yBase + y]
            let edit = phantom_rectangle_clear(line.erasePage, left, right - left + 1, iso)
            if edit.changes == -1 {
                // Background-only cells need native color conversion and
                // style interning. Rust leaves the entire row untouched.
                for col in left...right {
                    let cell = line.packedCell(at: col)
                    guard !cell.isProtected || iso,
                          let blank = cellArena.replacingContent(of: cell, with: " ", widthState: .narrow)
                    else { continue }
                    line.setPackedCell(blank, at: col)
                }
            } else if edit.changes > 0 {
                line.recordErase(edit)
            }
        }
    }
}
