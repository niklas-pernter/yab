"""Build a read-only Swift compiler overlay for the pinned SwiftTerm sources."""
import hashlib
import json
from pathlib import Path
import sys

SCANNER = "77a2df118c98e875cf91e18567c5accb5c48290d648a3c5a8bbaa296282b8777"
LIST = "4f4e2e1bbf7adbde4b542670b688adad189cedea7519dbf38526fdeab0e03498"
STATUS = "765d90f28ea6f57d1882f186893754f2b37ae8fd9736e80dc0385967e1e5337a"
PARSER = "2f44ba4e0fd7bb0b4f3a7f3c46e9bf4c23302098461cce3523bd819403031992"
CHAR_DATA = "798b9bc42c6684e87f7b4a4e0015bbd2ec873938d2b4bc903694a996e71faea2"
PARAMETERS = "55f62a4d9203791c48a384c07dc6f9a84d872ac9f2cc380c94a4cb02536f4321"


def checked(file, expected):
    data = file.read_bytes()
    if hashlib.sha256(data).hexdigest() != expected:
        raise ValueError(f"Review the Phantom overlay for the new SwiftTerm source in {file.name}")
    return data.decode()


def ring(source):
    def replace(text, start, end, code):
        i = text.rindex(start)
        j = text.index(end, i + len(start))
        return text[:i] + code + text[j:]

    text = replace(source, "        storage [getCyclicIndex(count)] = value\n        if count == capacity {",
                   "#if SWIFTTERM_EMBEDDED", """        let row = phantom_ring(startIndex, count, capacity, true, 0)
        storage[row.slot] = value
        startIndex = row.head
        count = row.count
""")
    text = replace(text, "        let index = startIndex\n        let next = startIndex &+ 1",
                   "        // Borrow the line", """        let row = phantom_ring(startIndex, count, capacity, true, 0)
        let index = row.slot
        startIndex = row.head
""")
    text = replace(text, "        let c = count > self.count ? self.count : count",
                   "\n    }", """        let row = phantom_ring(startIndex, self.count, capacity, false, max(0, count))
        startIndex = row.head
        self.count = row.count""")
    return "import PhantomTabs\n" + text


def scanner(source):
    # Preserve the short scalar prefix for single keystrokes. Borrow only
    # the longer spans, including the OSC end delimiter on the parser thread.
    for mode, name, arg in [(0, "C0", "0"), (1, "NonASCII", "0"), (2, "C0OrByte", "value")]:
        marker = f"            index = wordScan{name}("
        i = source.index("#if DEBUG\n" + marker)
        j = source.index("#endif", i) + len("#endif")
        source = source[:i] + f"""            return bytes.withUnsafeBufferPointer {{ buffer in
                index + phantom_scan(buffer.baseAddress!.advanced(by: index), buffer.count - index, {mode}, {arg})
            }}""" + source[j:]
    return "import PhantomTabs\n" + source


def parameters(source):
    # Rust now owns the slots. Keep SwiftTerm's synchronous parameter view.
    return source[source.index("/// A read-only view of one sequence"):]


def parser(source):
    # Keep SwiftTerm's handlers and public OSC API. Replace the transition
    # table, accumulation buffers and parse loop in the pinned source.
    api = source[source.index("protocol  DcsHandler"):source.index("final class EscapeSequenceParser")]
    handlers = source[source.index("    /// Signature for a synchronous OSC override"):source.index("    var initialState:")]
    dispatch = source[source.index("    // MARK: - Dispatch Methods"):source.index("    func reset (_ terminal:")]
    decimal = source[source.index("    /// Parses a complete decimal value"):]
    bridge = (Path(__file__).parent / "phantom/Parser.swift").read_text()
    declaration, methods = bridge.removesuffix("}\n").split("\n", 1)
    return ("import Foundation\nimport PhantomTabs\ntypealias cstring = [UInt8]\n" +
            api + declaration + "\n" + handlers + methods + dispatch + decimal)


def status(source, reference_store):
    if not reference_store:
        start = source.index("struct TerminalProgramStatusStore {")
        end = source.index("extension Terminal {", start)
        bridge = Path(__file__).parent / "phantom/TerminalProgramStatusStore.swift"
        source = source[:start] + bridge.read_text() + "\n" + source[end:]
    i = source.index("    static func parse(_ data: ArraySlice<UInt8>) -> ProgramStatusReport? {")
    return "import PhantomTabs\n" + source[:i] + """    static func parse(_ data: ArraySlice<UInt8>) -> ProgramStatusReport? {
        // ID, app, title and message limits in bytes. Swift owns the
        // resulting strings. No string or buffer escapes via Rust.
        withUnsafeTemporaryAllocation(of: UInt8.self, capacity: 128 + 32 + 192 + 2048) { output in
            let fields = data.withUnsafeBufferPointer {
                phantom_status($0.baseAddress, $0.count, output.baseAddress, output.count)
            }
            guard fields.state != 0 else { return nil }
            var start = 0
            func take(_ length: Int) -> String? {
                guard length >= 0 else { return nil }
                defer { start += length }
                return String(decoding: output[start..<(start + length)], as: UTF8.self)
            }
            let id = take(fields.id) ?? ""
            let state: TerminalProgramStatusState
            switch fields.state {
            case 1: state = .idle
            case 2: state = .working
            case 3: state = .done
            case 4: state = .blocked
            case 5: state = .error
            case 6: return Self(id: id, clear: true, record: nil)
            default: return nil
            }
            let kind: TerminalProgramStatusKind?
            switch fields.kind {
            case 1: kind = .permission
            case 2: kind = .question
            case 3: kind = .auth
            default: kind = nil
            }
            let app = take(fields.app)
            let record = TerminalProgramStatus(id: id, state: state, kind: kind,
                progress: fields.progress < 0 ? nil : fields.progress, app: app, effectiveApp: app,
                title: take(fields.title), message: take(fields.message))
            return Self(id: id, clear: false, record: record)
        }
    }
}
"""


# The cell bit layout and Unicode property flags are part of the ABI.
# Reject a new dependency until both sides have been checked together.
GRID = {
    "Terminal": "995e2a58d716824adb8c3f566e55b63837d492a8f0fde702ff61e96c0cb4ffbb",
    "CellStorage": "2f79fedc6c48dc68d0790f8529b19d36f7061a0466b243734e96ad760e605367",
    "BufferLine": "e5a20e34bfce94f30bf0b4c43d7b1768576dd8951b085602df4691b73b73b0e1",
    "Buffer": "b078f600b4e847a9ff87f691bc50ad771fa3de6ada23f4581c8e214038da63e8",
}
UTILITIES = "a383ae01930de353982c13cdb2d8e00fa59c0ee507d650a0e62bd582e6451197"
WIDTHS = "e1a38cc88cf5547ee25b5be3d018cf954bda8b9296763cc2013dd3579523a6d3"


def storage(source, replace):
    # Preserve SwiftTerm's native cell conversions and diagnostics. Neither
    # allocation nor identifier lookup survives in the host implementation.
    text = source["CellStorage"]
    bridge = (Path(__file__).parent / "phantom/Cells.swift").read_text()

    def part(start, end):
        i = text.index(start)
        return text[i:text.index(end, i + len(start))].rstrip()

    conversions = part("    /// Creates a scalar cell from an attribute identifier",
                       "    /// The largest number of attributes")
    decode = part("    @inline(__always)\n    func logicalCode(for cell:", "\n}")
    decode = decode.replace("grapheme(for: cell.content)?.first", "withCluster(cell.content) { $0[0] }")
    decode = decode.replace("grapheme(for: cell.content)?.last", "withCluster(cell.content) { $0[$0.count - 1] }")
    for body in ['return clusterText(cell.content).first ?? " "', 'return clusterText(cell.content)']:
        i = decode.index("            guard let values = grapheme(for: cell.content)")
        j = decode.index("\n        case .backgroundPalette", i)
        decode = decode[:i] + "            " + body + decode[j:]
    bridge = bridge.replace("    // Insert pinned cell conversions here.", conversions + "\n\n" + decode)
    accessors = part("    @inline(__always)\n    func rawCell(at index:", "    /// Writes one validated ASCII run")
    bridge = bridge.replace("    // Insert pinned single-cell accessors here.", accessors)
    diagnostics = part("    // Compatibility diagnostics", "\n}").replace("cells.", "entries.")
    bridge = bridge.replace("    // Insert pinned diagnostics here.",
                            "    private var entries: [PackedCell] { (0..<count).map { cells[$0] } }\n" + diagnostics)
    # PackedCellView remains between the arena and the page in the upstream file.
    views = text[text.index("\n}", text.index("    func logicalCode(for cell:")) + 2:
                 text.index("/// Owns the contiguous 8-byte cells")]
    source["CellStorage"] = text[:text.index("final class CellArena {")] + views + bridge

    def line(signature, body):
        marker = "    func " + signature
        i = source["BufferLine"].index(marker)
        opening = source["BufferLine"].index("{", i)
        replace("BufferLine", source["BufferLine"][i:opening + 1], "\n    }",
                source["BufferLine"][i:opening + 1] + "\n        " + body)

    # The generation changes for each seam and once for the complete edit.
    for op, insert, delta in [("insert", "true", "n"), ("delete", "false", "-n")]:
        line(op + "PackedCells(", f"""defer {{ invalidateUsedLength() }}
        guard rightMargin >= 0, rightMargin < storage.count, pos >= 0, n >= 0 else {{ return }}
        let pos = pos % (rightMargin + 1)
        let repairs = storage.shift(at: pos, by: n, margin: rightMargin, fill: fill, insert: {insert})
        precondition(repairs >= 0)
        for _ in 0..<repairs {{ bump() }}
        marksShift(from: pos, by: {delta}, rightMargin: rightMargin)
        bump()""")
    line("repairWideSeam(at x:", """if storage.repairWideSeam(at: x) { bump() }""")
    line("getTrimmedLength (limit: Int)", "storage.phantomTextEnd(limit)")
    replace("BufferLine", "    public func getTrimmedLength () -> Int", "\n    }",
            "    public func getTrimmedLength () -> Int {\n        storage.phantomTextEnd(storage.count)")
    replace("BufferLine", "    public func hasAnyContent () -> Bool", "\n    }",
            "    public func hasAnyContent () -> Bool {\n        storage.hasAnyContent()")


def resize(source, replace):
    # Keep SwiftTerm's copyFrom and semantic prompt updates intact. Only
    # the row traversal, viewport arithmetic and layout change here.
    text = source["Buffer"]
    start = text.index("            // Copy buffer data to new locations, this needs to happen backwards")
    end = text.index("            // Adjust viewport as needed", start)
    copy = text[start:end].rstrip().replace("wrappedLines.count - linesToAdd - 1", "original - 1")
    bridge = (Path(__file__).parent / "phantom/Resize.swift").read_text()
    bridge = bridge.replace("            // Insert the pinned backward copy here.", copy)
    replace("Buffer", "            // Resize rows in both directions as needed", "            scrollTop = 0",
            "            resizeViewport(newRows, newCols, newMaxLength, defaultBlank)\n")
    replace("Buffer", "    /// Gives a wrap cause to each continuation row",
            "    /// Removes the full-width mark")
    replace("Buffer", "    func reflowWider (", "    func reflow (")
    replace("Buffer", "                           nullCell: PackedCell) -> [Int]",
            "        var y = 0", """                           nullCell: PackedCell) -> [PhantomReflowRun] {
        var toRemove: [PhantomReflowRun] = []
""")
    replace("Buffer", "                toRemove.append (y + wrappedLines.count - countToRemove)",
            "\n            }", """                toRemove.append(PhantomReflowRun(at: i - countToRemove, count: countToRemove))""")
    # The row beyond the live ring is not a continuation candidate.
    replace("Buffer", "                i += 1\n                nextLine = lines [i]",
            "\n            }", """                i += 1
                if i < lines.count { nextLine = lines[i] }""")
    source["Buffer"] += "\n" + bridge


def grid(root, reference_resize=False):
    checked(root / "Utilities.swift", UTILITIES)
    checked(root / "UnicodeWidthData.swift", WIDTHS)
    source = {name: checked(root / (name + ".swift"), digest) for name, digest in GRID.items()}

    def replace(name, start, end, code=""):
        text = source[name]
        i = text.index(start)
        j = text.index(end, i + len(start))
        source[name] = text[:i] + code + text[j:]

    replace("Terminal", "        @inline(__always)\n        func byte(at index:",
            "        /// Returns the last scalar of the cell")
    replace("Terminal", "        @inline(__always)\n        func batchableScalar(",
            "        func widenCombinedCell(")
    replace("Terminal", "        /// Inserts a prefix of batchable scalars,",
            "        func putBack(", """        func insertScalarBatch(_ scratch: UnsafeMutableBufferPointer<UInt64>) -> Bool {
            guard batchingEnabled, bytesLeft() >= 2, buffer.allowsBulkInsert else { return false }
            let run = phantomBatch(data, start: start, pending: putback, offset: inputIndex,
                                   previous: cursorStartsNewGrapheme ? 0 : resolvePreviousScalar(),
                                   buffer: buffer, payload: hyperlinkPayloadCode, scratch: scratch)
            if run.partial { batchingEnabled = false }
            guard run.bytes > 0 else { return false }
            inputIndex += run.bytes
            previousScalar = run.last
            cursorStartsNewGrapheme = false
            return true
        }

""")
    # One scratch buffer for the complete print run, including scalar
    # fallback and the early return that retains a split UTF-8 sequence.
    terminal = source["Terminal"]
    start = terminal.index("        while hasNext() {\n            if insertScalarBatch()")
    end = terminal.index("\n    }\n\n    public func getCharacter ", start)
    body = terminal[start:end].replace("insertScalarBatch()", "insertScalarBatch(scratch)")
    source["Terminal"] = terminal[:start] + """
        withUnsafeTemporaryAllocation(of: UInt64.self, capacity: 512) { scratch in
""" + "\n".join("    " + line for line in body.splitlines()) + "\n        }" + terminal[end:]

    if reference_resize:
        replace("Buffer", "    // Gets the new line lengths for a given wrapped line.", "    struct InsertionSet")
    else:
        resize(source, replace)
    replace("Buffer", "    /// Inserts scalars of width 1 or 2", "    func insertCharacter(")
    replace("BufferLine", "    /// Writes validated Unicode scalars.",
            "    @inline(__always)\n    func packedCode(")
    # Seam repair moves into the same write as the ASCII cells.
    for marker in ("_ bytes: ArraySlice<UInt8>", "_ bytes: Span<UInt8>"):
        text = source["BufferLine"]
        start = text.index("    func setPackedAsciiRun(" + marker)
        i = text.index("        if destinationStart > 0,", start)
        j = text.index("        let template =", i)
        source["BufferLine"] = text[:i] + text[j:]
    storage(source, replace)
    bridge = (Path(__file__).parent / "phantom/Grid.swift").read_text()
    sections = dict(part.split("\n", 1) for part in bridge.split("// MARK: ")[1:])
    if sections.keys() != source.keys():
        raise ValueError("Incomplete Phantom terminal grid bridge")
    return {name + ".swift": "import PhantomTabs\n" + text + "\n" + sections[name]
            for name, text in source.items()}


def screen(files, method, reference_scroll):
    # Only the grid overlay exposes owned PhantomCells. The reference grid
    # retains all of SwiftTerm's original line and column operations.
    for name, code in [("cmdInsertLines", "L"), ("cmdDeleteLines", "M"),
                       ("cmdScrollUp", "S"), ("cmdScrollDown", "T")]:
        restrict = "restrictCursor()\n        " if code == "M" else ""
        method(name, restrict + f'shiftScreen(UInt8(ascii: "{code}"), pars)')
    method("cmdIndex", """cursorStartsNewGrapheme = true
        restrictCursor()
        advanceScreen(buffer, feed: false)""")
    method("cmdEraseInLine", 'eraseLine(_buffer, UInt8(ascii: "K"), pars, collect)')
    method("cmdEraseChars", 'eraseLine(_buffer, UInt8(ascii: "X"), pars, collect)')
    method("cmdEraseInDisplay", """buffer.pendingWrap = false
        eraseDisplay(pars.isEmpty ? 0 : pars[0], iso: characterProtectionMode == .iso,
                     dec: collect.count == 1 && collect[0] == 63, kitty: true)""")
    method("eraseEntireDisplay", "eraseDisplay(2, iso: false, dec: false, kitty: false)")
    method("cmdSelectiveEraseRectangularArea", "clearScreenArea(pars)")
    method("csiCopyRectangularArea", "if collect == [36] { copyScreenArea(ipars) }")
    method("resetBufferLine")

    text = files["Terminal.swift"]
    i = text.index("    // Helper method to erase cells in a terminal row.")
    j = text.index("    // CSI Ps L", i)
    text = text[:i] + text[j:]
    i = text.index("{", text.index("    final func getRectangleFromRequest"))
    j = text.index("\n    }", i)
    text = text[:i] + """{
        let b = pars.startIndex
        let area = phantom_rectangle(screen(buffer), pars.count > 0 ? pars[b] : 1,
                                     pars.count > 1 ? pars[b + 1] : 1, pars.count > 2 ? pars[b + 2] : -1,
                                     pars.count > 3 ? pars[b + 3] : -1)
        guard area.height > 0 && area.width > 0 else { return nil }
        return (area.top, area.left, area.top + area.height - 1, area.left + area.width - 1)""" + text[j:]
    for name in ("csiX", "cmdDECERA"):
        i = text.index("for col in left...right {", text.index("    func " + name + " "))
        j = text.index("}", i) + 1
        text = text[:i] + "line.paintRectangle(left, width: right - left + 1, fill: fillData)" + text[j:]
    start = text.index("    private func cmdLineFeedBasic (buffer: borrowing Buffer)")
    i = text.index("{", start)
    j = text.index("\n    }", i)
    text = text[:i] + """{
        cursorStartsNewGrapheme = true
        advanceScreen(buffer, feed: true)""" + text[j:]

    # Preserve image ownership, selection adjustment and margin-specific
    # behavior on reverse index, including the stale scrollback guard.
    start = text.index("    func reverseIndex ()")
    i = text.index("        // When left/right margins", start)
    j = text.index("                let topRow =", i)
    end = text.index("        } else if buffer.y > 0 {", j)
    body = text[j:end].rstrip().removesuffix("            }")
    body = body[:body.index("                    // Full-width scrolling")] + """                    guard buffer.lines.rotateRegion(top: topRow, bottom: bottomRow, delta: 1) else { return }
""" + body[body.index("                    buffer.lines[topRow] = buffer.getBlankLine"):]
    files["Terminal.swift"] = text[:i] + """        let next = phantom_advance_line(screen(buffer), true, false)
        if next.scroll {
""" + "\n".join(line[4:] for line in body.rstrip().splitlines()) + """
        } else if buffer.y != next.y {
            buffer.y = next.y
        }""" + text[text.index("\n    }", end):]

    text = files["CircularList.swift"]
    i = text.index("        let firstPhysicalIndex = startIndex", text.index("private func shiftUpAndRecycleLines"))
    j = text.index("        // The former top row", i)
    files["CircularList.swift"] = text[:i] + """        guard rotateRegion(top: top, bottom: bottom, delta: -1) else { return nil }
        let lines = storage
        let bottomSlot = getCyclicIndex(bottom)
""" + text[j:]

    names = ["Screen.swift", "Erase.swift"]
    if not reference_scroll:
        scroll(files)
        names.append("Scroll.swift")
    bridge = "\n".join((Path(__file__).parent / "phantom" / name).read_text() for name in names)
    if not reference_scroll:
        bridge = bridge.replace("private func advanceScreen(", "private func advanceRegion(", 1)
    for section in bridge.split("// MARK: ")[1:]:
        name, code = section.split("\n", 1)
        files[name + ".swift"] += "\n" + code


def scroll(files):
    text = files["Terminal.swift"]
    i = text.index("    /// Keep this ownership boundary out of line.", text.index("    final func scroll (isWrapped:"))
    j = text.index("    //\n    // ESC n", i)
    text = text[:i] + text[j:]
    i = text.index("            for buffer in [normalBuffer, altBuffer] {", text.index("    public func garbageCollectPayload()"))
    j = text.index("        }\n        let released = payloads.release", i)
    files["Terminal.swift"] = text[:i] + """            normalBuffer.lines.markPayloads(into: bits)
            altBuffer.lines.markPayloads(into: bits)
""" + text[j:]


def output(files, use_screen, use_tail):
    terminal = files["Terminal.swift"]
    # Direct callers still scan their text. The stream parser already found
    # the ASCII prefix while locating the end of the same printable run.
    i = terminal.index("    private func handlePrintBorrowed(_ data: Span<UInt8>, buffer: borrowing Buffer)")
    j = terminal.index("    /// The part of a print run", i)
    method = terminal[i:j].replace("buffer: borrowing Buffer)", "buffer: borrowing Buffer, ascii: Int? = nil)")
    method = method.replace("let end = ByteRunScanner.firstNonASCIIByte", "let end = ascii ?? ByteRunScanner.firstNonASCIIByte")
    bridge = (Path(__file__).parent / "phantom/Output.swift").read_text()
    if not use_tail:
        i = bridge.index("        var index = 0")
        j = bridge.index("            if run.length > 0", i)
        bridge = bridge[:i] + "        for run in runs {\n" + bridge[j:]
    if not use_screen:
        bridge = bridge.replace("advanceScreen(activeBuffer, feed: true, returning: run.ending == 2)",
                                "if run.ending == 2 { cmdCarriageReturn() }\n                cmdLineFeedBasic(activeBuffer: &activeBuffer)")
    files["Terminal.swift"] = terminal[:i] + method + terminal[j:] + "\n" + bridge


def commands(root, files, reference_screen, reference_scroll):
    # Reuse the same terminal and buffer as the grid integration. Each
    # replacement targets exactly one method in the hash-checked source.
    checked(root / "CharData.swift", CHAR_DATA)
    for name in ("Terminal", "Buffer"):
        path = name + ".swift"
        if path not in files:
            files[path] = "import PhantomTabs\n" + checked(root / path, GRID[name])
    files["CsiParameters.swift"] = "import PhantomTabs\n" + files["CsiParameters.swift"]

    def method(name, body=None, target="Terminal.swift"):
        text = files[target]
        marker = "    func " + name + " "
        if name == "cmdCharAttributes":
            marker = "    @inline(__always)\n    private func cmdCharAttributes("
        if name == "restrictCursor":
            marker = "    func restrictCursor()"
        if text.count(marker) != 1:
            raise ValueError("Ambiguous SwiftTerm method " + name)
        start = text.index(marker)
        opening = text.index("{", start)
        end = text.index("\n    }", opening)
        if body is None:
            text = text[:start] + text[end + len("\n    }"):]
        else:
            text = text[:opening+1] + "\n        " + body + text[end:]
        files[target] = text

    for name in ("cmdCharAttributes", "reverseWrapBackward", "restrictCursor", "setCursor"):
        method(name)
    for name, code in [
        ("cmdCursorUp", "A"), ("cmdCursorDown", "B"), ("cmdCursorNextLine", "E"),
        ("cmdCursorPrecedingLine", "F"), ("cmdCursorCharAbsolute", "G"),
        ("cmdCharPosAbsolute", "G"), ("cmdHVPosition", "f"), ("cmdVPositionRelative", "e"),
        ("cmdLinePosAbsolute", "d"), ("cmdHPositionRelative", "a"),
    ]:
        method(name, f'moveCursor(UInt8(ascii: "{code}"), pars)')
    method("cursorForward", 'moveCursor(UInt8(ascii: "C"), count)')
    method("cursorBackward", 'moveCursor(UInt8(ascii: "D"), count)')
    method("cmdCarriageReturn", "moveCursor(13)")
    method("cmdBackspace", """cursorStartsNewGrapheme = true
        if reverseWrapActive {
            reverseWrapBackward(count: 1)
        } else {
            restrictCursor()
            cursorBackward(count: 1)
        }""")
    method("cmdCursorForwardTab", """cursorStartsNewGrapheme = true
        guard cols > 1 else { return }
        buffer.x = buffer.nextTabStop(marginMode: marginMode, count: pars.isEmpty ? 1 : pars[0])""")
    method("cmdCursorBackwardTab", """cursorStartsNewGrapheme = true
        buffer.x = buffer.previousTabStop(count: pars.isEmpty ? 1 : pars[0])""")
    for name in ("nextTabStop", "previousTabStop"):
        method(name, target="Buffer.swift")
    use_screen = "BufferLine.swift" in files and not reference_screen
    if use_screen:
        screen(files, method, reference_scroll)
        files["EscapeSequenceParser.swift"] = files["EscapeSequenceParser.swift"].replace(
            "                case PhantomControl:\n",
            "                case PhantomControl:\n"
            "                    if terminal.redraw(event, input: input, position: &position) { break }\n", 1)
        if not reference_scroll:
            parser = files["EscapeSequenceParser.swift"]
            for action in ("PhantomPrint", "PhantomControl"):
                label = f"                case {action}:\n"
                guard = "" if action == "PhantomPrint" else "event.code == 0x6d && event.length == 0, "
                parser = parser.replace(label, label +
                    f"                    if {guard}terminal.printRichTail(event, input: input, position: &position) {{ break }}\n", 1)
            files["EscapeSequenceParser.swift"] = parser
    output(files, use_screen, use_screen and not reference_scroll)
    bridge = (Path(__file__).parent / "phantom/Commands.swift").read_text()
    for section in bridge.split("// MARK: ")[1:]:
        name, code = section.split("\n", 1)
        files[name + ".swift"] += "\n" + code


def ordinals(files, view, builder):
    # Preserve the pinned CoreText string builder and characterCount. The
    # dense array is requested only by the diagnostic replay.
    bridge = (Path(__file__).parent / "phantom/Ordinals.swift").read_text()
    i = view.index("/// A rendered fragment that starts at a specific column")
    view = view[:i] + bridge + "\n\n" + view[i:]
    view = view.replace("    let utf16ToCellOrdinal: [Int]", """    let ordinals: PhantomCellMap
    var utf16ToCellOrdinal: [Int] { (0..<ordinals.units).map(ordinals.ordinal) }""")
    i = view.index("        if index >= 0 && index < utf16ToCellOrdinal.count")
    j = view.index("\n    }", i)
    view = view[:i] + "        ordinals.ordinal(index)" + view[j:]

    i = view.index("        private var utf16ToCellOrdinal: [Int]")
    j = view.index("        init(column: Int, columnWidth:", i)
    view = view[:i] + "        private var lengths = PhantomCellLengths()\n\n" + view[j:]
    i = view.index("            let location = attributedString.length", i)
    view = view[:i] + """            var batch = PhantomCellLengths()
            for length in cellUTF16Lengths { batch.append(length) }
            append(text: text, attributes: attributes, batch: batch)
        }

        mutating func append(text: String, attributes: SnapshotTextAttributes, batch: PhantomCellLengths) {
""" + view[i:]
    i = view.index("            for length in cellUTF16Lengths", view.index("            characterCount += 1", i))
    j = view.index("\n        }", i)
    view = view[:i] + "            lengths.append(batch)" + view[j:]
    view = view.replace("utf16ToCellOrdinal: utf16ToCellOrdinal)", "ordinals: PhantomCellMap(lengths))")
    files["Apple/AppleTerminalView.swift"] = "import PhantomTabs\n" + view

    builder = builder.replace("var pendingCellLengths: [Int] = []", "var pendingCellLengths = PhantomCellLengths()")
    builder = builder.replace("cellUTF16Lengths: pendingCellLengths", "batch: pendingCellLengths")
    return builder.replace("pendingCellLengths = []", "pendingCellLengths = PhantomCellLengths()")


def snapshot_scroll(source):
    # A matching row still changes position. Keep search, bidi, images and
    # the revision at that position on the same path as a normal scroll.
    bridge = (Path(__file__).parent / "phantom/SnapshotScroll.swift").read_text()
    i = source.index("// MARK: - External sources")
    source = source[:i] + bridge + "\n\n" + source[i:]
    source = source.replace("        let line: BufferLine\n", """        private(set) var line: BufferLine
        var shifted = false
        var hasBlink = false
        var featureWidth = -1
        var standalone = false
""", 1)
    source = source.replace("    var cols = 0\n", "    private var clusterColumns: [Int] = []\n    var cols = 0\n", 1)
    # Both the live and external frame paths use the same packed-row metadata.
    for width in ("cols", "columns"):
        marker = "                let limit = min(" + width + ", source.count)\n"
        start = source.rindex("                destination.resolvedCharacters.removeAll", 0, source.index(marker))
        end = source.index("\n                }", source.index(marker)) + len("\n                }")
        source = source[:start] + f"                resolveFeatures(destination, from: source, width: {width})" + source[end:]
        i = source.rindex("destination.sourceGeneration != source.generation", 0, start)
        source = source[:i] + f"destination.featureWidth != {width} || " + source[i:]
    source = source.replace("        if cellArenaSnapshot?.synchronizeSnapshotPrefix(from: sourceArena) != true {",
                            """        let sameArena = cellArenaSnapshot?.synchronizeSnapshotPrefix(from: sourceArena) == true
        if !sameArena {""", 1)
    i = source.index("        firstRow = buffer.yDisp")
    source = source[:i] + """        if sameArena && isAltBuffer == terminal.isCurrentBufferAlternate {
            reuseScrolledRows(buffer, arena: snapshotArena)
        }
""" + source[i:]
    source = source.replace("            let bidiChanged = contentChanged || bidiInputsChanged ||",
                            """            let shifted = destination.shifted
            destination.shifted = false
            if shifted { anyContentChanged = true }
            let bidiChanged = contentChanged || shifted || bidiInputsChanged ||""", 1)
    # A full repaint by a TUI can overwrite an entire row with the same
    # cells. Preserve separate checks for cursor, style, bidi and images.
    i = source.index("            let contentChanged = destination.sourceIdentity")
    source = source[:i] + """            if sameArena, destination.line.cellArena === snapshotArena,
               destination.featureWidth == cols, destination.sourceGeneration != source.generation,
               destination.sourceIdentity == ObjectIdentifier(source.renderIdentity),
               source.matchesSnapshot(destination.line) {
                destination.recordSource(source)
            }
""" + source[i:]
    # The default paragraph revision hashes the live generation. For a
    # single unwrapped line that would invalidate an identical repaint
    # despite the exact cell comparison above. Wrapped paragraphs retain
    # SwiftTerm's full dependency check, including offscreen neighbors.
    i = source.index("            let bidiRevision = TerminalBidi.layoutRevision(", i)
    j = source.index("            let shifted = destination.shifted", i)
    source = source[:i] + """            let standalone = !source.isWrapped &&
                (absoluteRow + 1 >= buffer.lines.count || !buffer.lines[absoluteRow + 1].isWrapped)
            let bidiRevision = standalone ? 0 : TerminalBidi.layoutRevision(
                row: absoluteRow, buffer: buffer, maximumRows: maximumBidiParagraphRows)
            let boundaryChanged = destination.standalone != standalone
            destination.standalone = standalone
""" + source[j:]
    source = source.replace("let bidiChanged = contentChanged || shifted || bidiInputsChanged ||",
                            "let bidiChanged = contentChanged || shifted || boundaryChanged || bidiInputsChanged ||", 1)
    return "import PhantomTabs\n" + source


def paint(root, files):
    # The row encoder replaces two uses of the pinned default getText
    # callback. Any custom provider still receives the original CharData.
    checked(root / "TerminalRowText.swift", "ccb4cdd06fb5520efa02b86c465f6ef6e5695a01c08656204395f4f0e2ea00f6")
    checked(root / "EmbeddedSupport.swift", "678517460af318b7356a747c054d399a51e9ddd1ad01db13e368cf2565b98f92")
    snapshot = checked(root / "Apple/TerminalSnapshot.swift", "f93b044a114b056629263d48d54fd18a7cc3f206cabbaa7aedeac20992641331")
    files["Apple/TerminalSnapshot.swift"] = snapshot_scroll(snapshot)
    owner = checked(root / "Apple/TerminalRenderOwner.swift",
                    "0cd8751fbdd08f8c0337d0bd886f7c51f679426ce6db7f7d292119fee994ea70")
    i = owner.index("            let limit =", owner.index("private static func blinkRows"))
    j = owner.index("                result.append(", i)
    files["Apple/TerminalRenderOwner.swift"] = owner[:i] + "            if row.hasBlink {\n" + owner[j:]
    view = checked(root / "Apple/AppleTerminalView.swift", "13dddfcb801d4d27943113156d0c120bda47380bb35be4e14a9372f463f6f7b1")
    checked(root / "Apple/Metal/PlainTextFont.swift", "8c085a50d97cf10143cd2b01ed778bd99dcadc31339d380220e17b1facf42939")
    search = checked(root / "SearchLineCache.swift", "24eaa00f041336e30fee8fcd9c40981ed3164136ea040374ee3856354c2e2c5e")
    builder = checked(root / "Apple/SnapshotTextBuilder.swift", "f1ca772d414eed3a4ebb4a184475d614186bc09c7973921a275bf1354ef2e05a")
    # Borrow the renderer's buffers for this call only. A reentrant build
    # gets its own storage, and a returned PlainRow retains its own bytes.
    builder = builder.replace("final class SnapshotTextBuilder {", """final class SnapshotTextBuilder {
    private var paintScratch: PhantomPaintRow?""", 1)
    i = search.index("            var string = buffer.translateBufferLineToString(")
    j = search.index("            if lineWrapsToNext,", i)
    files["SearchLineCache.swift"] = search[:i] + """            var string = line.displayText(trim: !lineWrapsToNext && trimRight)

""" + search[j:]
    terminal = files["Terminal.swift"]
    i = terminal.index("        terminalReplacingNulls(buffer.translateBufferLineToString(")
    j = terminal.index("\n", i)
    files["Terminal.swift"] = terminal[:i] + "        buffer.lines[line].displayText(trim: true, from: start, to: end)" + terminal[j:]
    line = files["BufferLine.swift"]
    i = line.index("        if !skipNullCellsFollowingWide {", line.index("    public func translateToString ("))
    files["BufferLine.swift"] = line[:i] + """        if textProvider == nil && characterProvider == nil {
            return storage.rowText(from: startCol, to: endCol, trim: trimRight,
                                   skipWide: skipNullCellsFollowingWide, spaces: false)
        }
""" + line[i:]

    # Run the pinned style and font logic once for a whole ASCII run.
    # The original per-cell path remains for native glyphs and bidi.
    i = builder.index("        var searchMatches =", builder.index("    func buildAttributedString ("))
    j = builder.index("        var col = 0", i)
    builder = builder[:i] + """        let matches = context.searchMatchColumns(forRow: absoluteRow)
        var searchMatches = SearchMatchCursor(matches)
        let scratch = paintScratch ?? PhantomPaintRow()
        paintScratch = nil
        defer { paintScratch = scratch }
        let spans = snapshotRow.bidiLayout == nil && context.glyphFallbackProvider == nil
            ? scratch.prepare(line, absoluteRow, context, selectionColumns, matches) : nil
""" + builder[j:]
    i = builder.index("            // Render Powerline separators independently")
    builder = builder[:i] + """            if let spans {
                let n = spans.append(col, hidden: textHidden, to: &pendingText, lengths: &pendingCellLengths)
                if n > 0 {
                    col += n
                    visualCol += n
                    previousPlaceholder = nil
                    previousPlaceholderAttribute = nil
                    continue
                }
            }

""" + builder[i:]
    i = builder.index("        var searchMatches =", builder.index("    func plainRow ("))
    j = builder.index("        var runs: [PlainRun]", i)
    builder = builder[:i] + """        let matches = context.searchMatchColumns(forRow: absoluteRow)
        var searchMatches = SearchMatchCursor(matches)
        let scratch = paintScratch ?? PhantomPaintRow()
        paintScratch = nil
        defer { paintScratch = scratch }
        guard let spans = scratch.prepare(line, absoluteRow, context, selectionColumns, matches),
              spans.plain else { return nil }
        var codes = spans.bytes
        spans.bytes = []
""" + builder[j:]
    i = builder.index("        for col in 0..<cols {", builder.index("    func plainRow ("))
    j = builder.index("            let styleKey = cell.attributeKey", i)
    k = builder.index("        return PlainRow(", j)
    body = builder[j:k].replace("codes.append(textHidden || code == 0 ? 0x20 : UInt8(code))",
                                "if textHidden { for i in col..<end { codes[i] = 0x20 } }")
    body = body.replace("col + 1", "end")
    builder = builder[:i] + """        var col = 0
        while col < cols {
            let end = col + spans.lengths[col]
            defer { col = end }
            let cell = line.packedView(at: col)
""" + body + builder[k:]
    files["Apple/SnapshotTextBuilder.swift"] = ordinals(files, view, builder)
    bridge = (Path(__file__).parent / "phantom/Paint.swift").read_text()
    for section in bridge.split("// MARK: ")[1:]:
        name, code = section.split("\n", 1)
        files[name + ".swift"] += "\n" + code


def frame_driver(root):
    text = checked(root / "Apple/FrameDriver.swift",
                   "c529cd0a7ae899d1525bcaad14665cae2c9d282cd36b45555ace54c2b3861a3a")
    start = text.index("    private struct State: Sendable {")
    end = text.index("    private func schedule(_ sink:", start)
    bridge = (Path(__file__).parent / "phantom/FrameSignal.swift").read_text()
    text = text[:start] + bridge + "\n\n" + text[end:]
    # Arm suspension before stopping the display link. On reattach consume
    # hidden output synchronously, before the first tick can paint stale rows.
    text = text.replace("        visibilitySuspended = shouldSuspend\n",
                        "        visibilitySuspended = shouldSuspend\n"
                        "        if changed { signal.setSuspended(shouldSuspend) }\n", 1)
    text = text.replace("        if !shouldSuspend {\n",
                        "        if !shouldSuspend {\n            consumeSignalOnMain()\n", 1)
    return "import PhantomTabs\n" + text + """
#if os(macOS)
extension LocalProcessTerminalView {
    // This view's scroll delegate is empty. Cursor and scroller presentation
    // can wait for the window, independently of PTY parsing and agent events.
    @MainActor public func deferHiddenPresentation() {
        frameSignal.deferHiddenUpdates()
    }
}
#endif
"""


def local_process(root):
    source = checked(root / "LocalProcess.swift",
                     "a33848a085fa5778f55c70157ec758e0fe03b6c3bb25bd2ca45f26e058617417")
    source = source.replace("    var childfd: Int32 = -1", """    var childfd: Int32 = -1
    var phantomOutput: Int32 = -1
    var phantomInput: [UInt8]?
    var phantomReplay = 0
    var phantomRead: (@Sendable (UnsafeBufferPointer<UInt8>, Int32) -> Void)?""", 1)
    source = source.replace("            return (debugTotal, logPath)", """            if let read = state.phantomRead {
                let skip = min(state.phantomReplay, data.count)
                state.phantomReplay -= skip
                if skip < data.count {
                    data.withUnsafeBufferPointer { bytes in
                        read(UnsafeBufferPointer(rebasing: bytes[skip...]), state.childfd)
                    }
                }
            }
            return (debugTotal, logPath)""", 1)
    source = source.replace("    public func send (data: ArraySlice<UInt8>) {", """    public func send (data: ArraySlice<UInt8>) {
        if session.withLock({ state in
            guard state.phantomInput != nil else { return false }
            state.phantomInput?.append(contentsOf: data)
            return true
        }) { return }""", 1)
    source = source.replace("            // The worker closes the descriptor after this callback.", """            if state.phantomOutput >= 0 {
                state.phantomOutput = -1
                let generation = state.generation
                dispatchQueue.async { [weak self] in
                    self?.childDidExit(generation: generation, status: nil)
                }
            }
            // The worker closes the descriptor after this callback.""", 1)
    return source + "\n" + (Path(__file__).parent / "phantom/Shell.swift").read_text()


def prepare(scratch, reference_store=False, reference_grid=False, reference_screen=False,
            reference_resize=False, reference_scroll=False, reference_paint=False):
    root = scratch.resolve() / "checkouts/SwiftTerm/Sources/SwiftTerm"
    files = {"Apple/FrameDriver.swift": frame_driver(root),
             "LocalProcess.swift": local_process(root),
             "CircularList.swift": ring(checked(root / "CircularList.swift", LIST)),
             "ByteRunScanner.swift": scanner(checked(root / "ByteRunScanner.swift", SCANNER)),
             "CsiParameters.swift": parameters(checked(root / "CsiParameters.swift", PARAMETERS)),
             "EscapeSequenceParser.swift": parser(checked(root / "EscapeSequenceParser.swift", PARSER)),
             "ProgramStatus.swift": status(checked(root / "ProgramStatus.swift", STATUS), reference_store)}
    if not reference_grid:
        files.update(grid(root, reference_resize))
    commands(root, files, reference_screen, reference_scroll)
    if reference_grid:
        # The upstream grid has no Rust arena for resolving cached styles.
        source = files["EscapeSequenceParser.swift"]
        start = source.index("                    if event.code == 0x6d && event.length == 0,")
        end = source.index("                    let parameters = CsiParameters(", start)
        files["EscapeSequenceParser.swift"] = source[:start] + source[end:]
    else:
        files["Terminal.swift"] += "\n" + (Path(__file__).parent / "phantom/Styles.swift").read_text()
    if not reference_grid and not reference_paint:
        paint(root, files)
        if not reference_store:
            # Publish the leader and records under the same lock. A queued
            # callback can be overtaken by another report on the PTY queue.
            mac = checked(root / "Mac/MacTerminalView.swift",
                          "d8e3dc5bffd7b947c2855b83a52d6eb7bac919a9ac428026b655837e7c5c0c12")
            files["Mac/MacTerminalView.swift"] = mac.replace(
                "programStatusState = Locked<[TerminalProgramStatus]>([])",
                "programStatusState = Locked<(records: [TerminalProgramStatus], leader: Int)>(([], -1))", 1)
            view = files["Apple/AppleTerminalView.swift"]
            view = view.replace("programStatusState.withLock { $0 = records }",
                                "programStatusState.withLock { $0 = (records, source.programStatusStore.leader) }", 1)
            files["Apple/AppleTerminalView.swift"] = view.replace(
                "programStatusState.withLock { $0 }", """programStatusState.withLock { $0.records }
    }

    public nonisolated func leadingProgramStatus(in records: [TerminalProgramStatus]) -> TerminalProgramStatus? {
        programStatusState.withLock { current in
            guard records.indices.contains(current.leader), records.count == current.records.count else { return nil }
            return records.withUnsafeBufferPointer { sent in
                current.records.withUnsafeBufferPointer { latest in
                    sent.baseAddress == latest.baseAddress ? sent[current.leader] : nil
                }
            }
        }""", 1)
    digest = hashlib.sha256("".join(files.values()).encode()).hexdigest()[:20]
    folder = scratch.resolve() / "phantom-terminal" / digest
    folder.mkdir(exist_ok=True, parents=True)
    roots = []
    for name, content in files.items():
        target = folder / name
        target.parent.mkdir(exist_ok=True, parents=True)
        if not target.exists() or target.read_text() != content:
            target.write_text(content)
        roots.append({"type": "file", "name": str(root / name), "external-contents": str(target)})
    overlay = folder / "overlay.json"
    body = json.dumps({"version": 0, "use-external-names": False, "roots": roots})
    if not overlay.exists() or overlay.read_text() != body:
        overlay.write_text(body)
    return overlay


if __name__ == "__main__":
    print(prepare(Path(sys.argv[1]), reference_store="--reference-store" in sys.argv[2:],
                  reference_grid="--reference-grid" in sys.argv[2:],
                  reference_screen="--reference-screen" in sys.argv[2:],
                  reference_resize="--reference-resize" in sys.argv[2:],
                  reference_scroll="--reference-scroll" in sys.argv[2:],
                  reference_paint="--reference-paint" in sys.argv[2:]))
