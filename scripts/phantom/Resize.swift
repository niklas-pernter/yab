// The live ring owns all row objects. Rust sees positions, counts and
// wrap offsets. Cell copies use SwiftTerm's prompt and image bookkeeping.
extension Buffer {
    private func viewport(height: Int, capacity: Int) -> PhantomTerminalViewport {
        PhantomTerminalViewport(count: lines.count, capacity: capacity, height: height,
                        base: yBase, display: yDisp, cursor: y, saved: savedY)
    }

    private func position(_ view: PhantomTerminalViewport) {
        yBase = view.base
        yDisp = view.display
        y = view.cursor
        savedY = view.saved
    }

    private func resizeViewport(_ newRows: Int, _ newCols: Int, _ limit: Int, _ blank: PackedCell) {
        var view = viewport(height: newRows, capacity: limit)
        let change = phantom_resize_rows(&view, rows)
        lines.count -= change.pop
        for _ in 0..<change.push {
            lines.push(makeBlankLine(cols: newCols, packedBlank: blank))
        }
        if change.trim > 0 { lines.trimStart(count: change.trim) }
        if lines.maxLength != limit { lines.maxLength = limit }
        position(view)
    }

    static func setReflowedWrapCauses(_ rows: [BufferLine], lengths: [Int], softSeams: [Int]) {
        guard rows.count > 1 else { return }
        if softSeams.isEmpty {
            for i in 1..<rows.count where rows[i].isWrapped {
                rows[i].wrapCause = i < lengths.count ? .screenEdge : .soft
            }
            return
        }
        var soft = [Bool](repeating: false, count: lengths.count)
        phantom_reflow_seams(lengths, lengths.count, softSeams, softSeams.count, &soft)
        for i in 1..<rows.count where rows[i].isWrapped {
            rows[i].wrapCause = i >= soft.count || soft[i] ? .soft : .screenEdge
        }
    }

    func reflowWider(_ oldCols: Int, _ oldRows: Int, _ newCols: Int, _ newRows: Int) {
        let removed = getLinesToRemove(oldCols: oldCols, newCols: newCols,
                                       bufferAbsoluteY: yBase + y, nullCell: PackedCell())
        guard !removed.isEmpty else { return }
        var view = viewport(height: newRows, capacity: lines.maxLength)
        var order = [Int](repeating: 0, count: lines.count)
        let kept = phantom_reflow_compact(&view, removed, removed.count, &order)
        // Survivors only move toward the start, including across ring wrap.
        for i in 0..<kept where i != order[i] {
            let line = lines[order[i]]
            lines[i] = line
        }
        lines.count = kept
        for _ in kept..<view.count {
            lines.push(makeBlankLine(cols: newCols, packedBlank: PackedCell()))
        }
        position(view)
    }

    func reflowNarrower(_ oldCols: Int, _ oldRows: Int, _ newCols: Int, _ newRows: Int) {
        var view = viewport(height: newRows, capacity: lines.maxLength)
        var runs: [PhantomReflowRun] = []
        var extra: [BufferLine] = []
        var row = lines.count
        while row > 0 {
            let end = row
            row -= 1
            let last = lines[row]
            let lastLineLength = last.getTrimmedLength()
            if !last.isWrapped && lastLineLength <= newCols { continue }
            while row > 0 && lines[row].isWrapped { row -= 1 }
            let original = end - row
            // The foreground program owns its cursor paragraph. Its
            // truncated rows can no longer form a continuous link.
            if (row..<end).contains(view.base + view.cursor) {
                for i in (row + 1)..<end where lines[i - 1].getTrimmedLength() > newCols {
                    lines[i].clearScreenEdgeWrap()
                }
                continue
            }

            var wrappedLines = (row..<end).map { lines[$0] }
            let destLineLengths = getNewLineLengths(wrappedLines: wrappedLines, oldCols: oldCols, newCols: newCols)
            guard !destLineLengths.isEmpty else { continue }
            let softSeams = softSeamOffsets(of: wrappedLines, cols: oldCols)
            let linesToAdd = destLineLengths.count - original
            let direction = wrappedLines[0].bidiState
            if linesToAdd > 0 {
                runs.append(PhantomReflowRun(at: end, count: linesToAdd))
                wrappedLines.reserveCapacity(destLineLengths.count)
                for _ in 0..<linesToAdd {
                    let line = getBlankLine(packedBlank: PackedCell(), isWrapped: true)
                    wrappedLines.append(line)
                    extra.append(line)
                }
            }
            Buffer.setReflowedWrapCauses(wrappedLines, lengths: destLineLengths, softSeams: softSeams)
            for line in wrappedLines { line.bidiState = direction }

            // Insert the pinned backward copy here.

            phantom_reflow_insert(&view, linesToAdd, extra.count)
            lines.count = view.count
            position(view)
        }
        guard !runs.isEmpty else { return }
        let original = lines.count
        let count = min(lines.maxLength, original + extra.count)
        var order = [Int](repeating: 0, count: count)
        let used = phantom_reflow_layout(runs, runs.count, original, &order, count)
        precondition(used == count)
        // An overflowing ring can move rows in both directions. Hold
        // exactly the surviving references until the writes are complete.
        let kept = order.map { $0 < original ? lines[$0] : extra[$0 - original] }
        lines.count = count
        // Extra rows use indices after the original row count. Even if
        // such an index equals its destination, the ring slot is new.
        for i in kept.indices where i >= original || order[i] != i { lines[i] = kept[i] }
    }
}
