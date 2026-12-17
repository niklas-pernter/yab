// Appended to the pinned SwiftTerm sources by phantom-terminal.py.
// MARK: CsiParameters
extension CsiParameters {
    func rendition(_ current: Attribute, colons: UInt64) -> PhantomRendition {
        phantom_sgr(base, count, colons, current.style.rawValue, current.underlineStyle.rawValue)
    }
}

// MARK: Terminal
extension Terminal {
    private func cmdCharAttributes(_ pars: CsiParameters) {
        let edit = pars.rendition(curAttr, colons: parser._parsColonMask)
        let defaults = CharData.defaultAttr
        func color(_ c: PhantomColor, _ old: Attribute.Color?, _ reset: Attribute.Color?) -> Attribute.Color? {
            switch c.kind {
            case 1: return reset
            case 2: return .ansi256(code: c.r)
            case 3: return .trueColor(red: c.r, green: c.g, blue: c.b)
            default: return old
            }
        }
        setCurrentAttribute(Attribute(
            fg: color(edit.foreground, curAttr.fg, defaults.fg) ?? defaults.fg,
            bg: color(edit.background, curAttr.bg, defaults.bg) ?? defaults.bg,
            style: CharacterStyle(rawValue: edit.style),
            underlineStyle: UnderlineStyle(rawValue: edit.underline) ?? .none,
            underlineColor: color(edit.line, curAttr.underlineColor, defaults.underlineColor)))
    }

    @inline(__always)
    private func screen(_ b: borrowing Buffer) -> PhantomScreen {
        PhantomScreen(x: b.x, y: b.y, cols: cols, rows: rows,
                      left: b.marginLeft, right: b.marginRight, top: b.scrollTop, bottom: b.scrollBottom,
                      margins: marginMode, origin: originMode)
    }

    // Setting either coordinate cancels pending wrap, even when clamped
    // to the original position. Only write the axes the command affects.
    private func moveCursor(_ code: UInt8, _ p: Int = 1, _ q: Int = 1) {
        cursorStartsNewGrapheme = true
        let b = buffer
        let next = phantom_motion(screen(b), code, p, q)
        switch code {
        case 0x41, 0x42, 0x64, 0x65:
            b.y = next.y
        case 0x45, 0x46, 0x66:
            b.y = next.y
            b.x = next.x
        default:
            b.x = next.x
        }
    }

    private func moveCursor(_ code: UInt8, _ pars: CsiParameters) {
        moveCursor(code, pars.isEmpty ? 1 : pars[0], pars.count > 1 ? pars[1] : 1)
    }

    final func moveCursorRun(_ event: PhantomParserEvent, input: UnsafeBufferPointer<UInt8>,
                             position: inout Int) -> Bool {
        guard event.length == 0, event.colons == 0, event.count <= 2,
              position + 2 < input.count, input[position] == 27, input[position + 1] == 91 else { return false }
        switch event.code {
        case 65...72, 96, 97, 100...102: break
        default: return false
        }
        let b = buffer
        let run = phantom_motion_run(screen(b), UInt8(event.code),
                                     event.count > 0 ? event.parameters[0] : 1,
                                     event.count > 1 ? event.parameters[1] : 1,
                                     reverseWrapActive, input.baseAddress!.advanced(by: position),
                                     input.count - position)
        guard run.consumed > 0 else { return false }
        cursorStartsNewGrapheme = true
        b.x = run.x
        b.y = run.y
        if run.last_dirty >= 0 {
            updateRange(borrowing: b, run.first_dirty)
            updateRange(borrowing: b, run.last_dirty)
        }
        position += run.consumed
        return true
    }

    func restrictCursor() {
        let b = buffer
        let next = phantom_motion(screen(b), 0, 0, 0)
        b.x = next.x
        b.y = next.y
        updateRange(borrowing: b, b.y)
    }

    func setCursor(col: Int, row: Int) {
        cursorStartsNewGrapheme = true
        let b = buffer
        updateRange(borrowing: b, b.y)
        let next = phantom_motion(screen(b), 0x48, row, col)
        b.x = next.x
        b.y = next.y
        updateRange(borrowing: b, b.y)
    }

    func reverseWrapBackward(count: Int) {
        let b = buffer
        let pending = b.pendingWrap
        restrictCursor()
        let next = phantom_wrap_back(screen(b), count, pending, reverseWraparoundExtended,
                                     Unmanaged.passUnretained(b).toOpaque()) { raw, row in
            let buffer = Unmanaged<Buffer>.fromOpaque(raw!).takeUnretainedValue()
            return buffer.lines[row + buffer.yBase].isWrapped
        }
        b.y = next.y
        b.x = next.x
        updateRange(b.y)
    }
}

// MARK: Buffer
extension Buffer {
    func previousTabStop(_ index: Int = -1, count: Int = 1) -> Int {
        phantom_tab_stop(tabStops, tabStops.count, index == -1 ? x : index, cols - 1, count, false)
    }

    func nextTabStop(marginMode: Bool, _ index: Int = -1, count: Int = 1) -> Int {
        phantom_tab_stop(tabStops, tabStops.count, index == -1 ? x : index,
                         marginMode ? marginRight : cols - 1, count, true)
    }
}
