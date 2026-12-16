// Inserted into the pinned AppleTerminalView.swift by the paint overlay.
// Record only the extra units after the first one in a terminal cell.
struct PhantomCellLengths {
    private(set) var units = 0
    private(set) var ranges: [PhantomContinuation] = []

    mutating func appendASCII(_ columns: Int) {
        units += columns
    }

    mutating func append(_ length: Int) {
        if length > 1 {
            ranges.append(PhantomContinuation(start: units + 1, count: length - 1))
        }
        units += max(1, length)
    }

    mutating func append(_ batch: PhantomCellLengths) {
        if units == 0 {
            self = batch
            return
        }
        for range in batch.ranges {
            ranges.append(PhantomContinuation(start: units + range.start, count: range.count))
        }
        units += batch.units
    }
}

/// Renderer-owned values. Ordinary code and logs use the UTF-16 offset
/// directly. A mixed segment carries one mask and prefix per 64 units.
struct PhantomCellMap {
    let units: Int
    private let blocks: [PhantomOrdinalBlock]

    init(_ lengths: PhantomCellLengths) {
        units = lengths.units
        guard !lengths.ranges.isEmpty else {
            blocks = []
            return
        }
        let count = (lengths.units - 1) / 64 + 1
        blocks = Array(unsafeUninitializedCapacity: count) { output, initialized in
            let ready = phantom_cell_ordinals(lengths.units, lengths.ranges, lengths.ranges.count,
                                              output.baseAddress, count)
            precondition(ready)
            initialized = count
        }
    }

    @inline(__always)
    func ordinal(_ index: Int) -> Int {
        guard units > 0 else { return 0 }
        let unit = index >= 0 && index < units ? index : units - 1
        guard !blocks.isEmpty else { return unit }
        let block = blocks[unit >> 6]
        let offset = unit & 63
        let mask = UInt64.max >> (63 - offset)
        return block.before + offset - (block.continuations & mask).nonzeroBitCount
    }
}
