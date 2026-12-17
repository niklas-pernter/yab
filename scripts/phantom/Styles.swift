// Appended to the pinned Terminal.swift when the Rust cell arena is active.
extension Terminal {
    // Rust returns only cached attributes with the current erase background.
    private func applyOutputPen(_ pen: PhantomPen) {
        parser._parsColonMask = pen.colons
        if pen.style != curStyleID {
            curAttr = cellArena.attribute(for: pen.style)
            curStyleID = pen.style
        }
    }

    final func printStyled(_ data: Span<UInt8>, input: UnsafeBufferPointer<UInt8>,
                           position: inout Int, first: PhantomParserEvent,
                           runs: inout [PhantomStyledRun], activeBuffer: inout Buffer) -> Bool {
        let arena = cellArena
        let count = arena.styleRuns(from: curStyleID, first: first, input: input,
                                    position: position, runs: &runs)
        guard count > 0 else { return false }
        var index = 0
        while index < count {
            if index > 0 { printStateReset() }
            // Only a horizontal write can skip intermediate attribute
            // changes. A wrap, hyperlink allocation or incomplete scalar
            // must see its own style before any native code can run.
            var committed = 0
            if index + 1 < count, runs[index].length > 0, runs[index].ascii == runs[index].length,
               charset == nil, readingBuffer.putbackBuffer.isEmpty, activeHyperlink == nil {
                if _buffer !== activeBuffer { activeBuffer = _buffer }
                committed = runs.withUnsafeBufferPointer { buffer in
                    activeBuffer.insertStyledRow(input, runs: UnsafeBufferPointer(rebasing: buffer[index..<count]))
                }
                if committed > 0 {
                    cursorStartsNewGrapheme = false
                    index += committed - 1
                }
            }
            let run = runs[index]
            if index > 0 { parser._parsColonMask = run.colons }
            // Only existing IDs with unchanged erase cells can enter this path.
            if run.style != curStyleID {
                curAttr = arena.attribute(for: run.style)
                curStyleID = run.style
            }
            position = run.end
            if committed == 0 && run.length > 0 {
                if _buffer !== activeBuffer { activeBuffer = _buffer }
                handlePrintBorrowed(data.extracting((run.end - run.length)..<run.end),
                                    buffer: activeBuffer, ascii: run.ascii)
                // A synchronous callback may replace the arena or change the
                // starting style. Resume normal parsing at the committed byte.
                if cellArena !== arena || curStyleID != run.style { break }
            }
            index += 1
        }
        return true
    }
}
