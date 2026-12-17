// Inserted into TerminalSnapshot.swift. A Row stays at its screen index.
// Exchange only the frame-owned cells, their source token and decoded text.
extension TerminalSnapshot.Row {
    fileprivate func exchangeContent(with donor: TerminalSnapshot.Row) {
        Swift.swap(&line, &donor.line)
        Swift.swap(&sourceIdentityToken, &donor.sourceIdentityToken)
        Swift.swap(&sourceGeneration, &donor.sourceGeneration)
        Swift.swap(&resolvedCharacters, &donor.resolvedCharacters)
        Swift.swap(&resolvedText, &donor.resolvedText)
        Swift.swap(&hasBlink, &donor.hasBlink)
        Swift.swap(&featureWidth, &donor.featureWidth)
        shifted = true
        donor.shifted = true
    }
}

private extension TerminalSnapshot {
    func resolveFeatures(_ destination: Row, from source: BufferLine, width: Int) {
        let limit = min(width, source.count)
        if clusterColumns.count < limit { clusterColumns = Array(repeating: 0, count: limit) }
        let features = source.rowFeatures(limit, columns: &clusterColumns)
        destination.featureWidth = width
        destination.hasBlink = features.blink
        destination.resolvedCharacters.removeAll(keepingCapacity: true)
        destination.resolvedText.removeAll(keepingCapacity: true)
        for i in 0..<features.clusters {
            let col = clusterColumns[i]
            let text = source.packedView(at: col).getText()
            destination.resolvedCharacters[col] = text.first
            destination.resolvedText[col] = text
        }
    }

    func reuseScrolledRows(_ buffer: Buffer, arena: CellArena) {
        let count = rows.count
        guard firstRow != buffer.yDisp || totalLinesTrimmed != buffer.totalLinesTrimmed,
              count > 1, cols == buffer.cols, rowCount == buffer.rows,
              buffer.yDisp >= 0, count == min(buffer.rows, buffer.lines.count - buffer.yDisp) else { return }
        withUnsafeTemporaryAllocation(of: PhantomSnapshotMatch.self, capacity: count) { matches in
            for i in rows.indices {
                let old = rows[i]
                guard old.line.cellArena === arena else { return }
                let source = buffer.lines[buffer.yDisp + i]
                matches[i] = PhantomSnapshotMatch(
                    previous: old.sourceIdentity.map { UInt64(UInt(bitPattern: $0)) } ?? 0,
                    generation: old.sourceGeneration,
                    current: UInt64(UInt(bitPattern: ObjectIdentifier(source.renderIdentity))),
                    updated: source.generation, donor: 0, target: 0)
            }
            let used = phantom_snapshot_scroll(matches.baseAddress, count, firstRow, totalLinesTrimmed,
                                               buffer.yDisp, buffer.totalLinesTrimmed)
            for i in 0..<used {
                let move = matches[i]
                rows[move.target].exchangeContent(with: rows[move.donor])
            }
        }
    }
}
