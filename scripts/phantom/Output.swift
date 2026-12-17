// Appended to the pinned Terminal.swift for access to the borrowed buffer.
extension Terminal {
    // Rust owns the descriptors until the next parser call and the caller
    // owns data for the entire batch. Recheck the active buffer after each
    // operation because a callback can feed more output into the terminal.
    final func printOutput(_ data: Span<UInt8>, from start: Int,
                           runs: UnsafeBufferPointer<PhantomPrintRun>, activeBuffer: inout Buffer) {
        var offset = start
        var index = 0
        while index < runs.count {
            let run = runs[index]
            if run.ending == 2, index + 1 < runs.count, _buffer.y == _rows - 1 {
                if _buffer !== activeBuffer { activeBuffer = _buffer }
                let tail = data.withUnsafeBufferPointer { input in
                    printTail(activeBuffer, runs: UnsafeBufferPointer(rebasing: runs[index...]),
                              input: UnsafeBufferPointer(rebasing: input[offset...]))
                }
                if tail.rows > 0 {
                    index += tail.rows
                    offset += tail.bytes
                    continue
                }
            }
            index += 1
            if run.length > 0 {
                if _buffer !== activeBuffer { activeBuffer = _buffer }
                let end = offset + run.length
                handlePrintBorrowed(data.extracting(offset..<end), buffer: activeBuffer, ascii: run.ascii)
                offset = end
            }
            if run.ending > 0 {
                if _buffer !== activeBuffer { activeBuffer = _buffer }
                cursorStartsNewGrapheme = true
                advanceScreen(activeBuffer, feed: true, returning: run.ending == 2)
                offset += Int(run.ending)
            }
        }
    }
}
