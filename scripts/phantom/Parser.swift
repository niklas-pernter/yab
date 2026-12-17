final class EscapeSequenceParser {
    // The parser owns partial commands. Take the stream out of the terminal
    // for each feed so a synchronous OSC observer can feed the same terminal
    // without mutating the outer command's borrowed parameters.
    private final class Stream {
        let raw: OpaquePointer
        var styles: [PhantomStyledRun] = []
        init(limit: Int) { raw = phantom_parser_new(limit)! }
        deinit { phantom_parser_free(raw) }
    }

    static let maximumParameterCount = 24
    private let maximumOscBytes: Int
    private var saved: Stream?
    private var resetSerial = 0
    var _parsColonMask: UInt64 = 0

    init(maximumOscBytes: Int = 65 * 1024 * 1024) {
        self.maximumOscBytes = max(0, maximumOscBytes)
    }

    func reset(_ terminal: Terminal) {
        resetSerial &+= 1
        saved = nil
        _parsColonMask = 0
        activeDcsHandler = nil
        terminal.printStateReset()
    }

    func parse(data: ArraySlice<UInt8>, _ terminal: Terminal) {
        parseBorrowed(data.span, terminal)
    }

    func parseBorrowed(_ data: Span<UInt8>, _ terminal: Terminal) {
        guard !data.isEmpty else { return }
        let serial = resetSerial
        let stream = saved ?? Stream(limit: maximumOscBytes)
        saved = nil
        var handler = activeDcsHandler
        var activeBuffer = terminal._buffer
        var position = 0
        defer { withExtendedLifetime(stream) {} }
        // Rust lends the command metadata until the next call. Any strings
        // handed to observers and DCS handlers need owned Swift storage.
        func copy(_ event: PhantomParserEvent) -> [UInt8] {
            Array(UnsafeBufferPointer(start: event.bytes, count: event.length))
        }

        data.withUnsafeBufferPointer { input in
            while position < input.count {
                let event = phantom_parser_next(stream.raw, input.baseAddress, input.count, &position)
                if event.reset_before { terminal.printStateReset() }
                switch event.action {
                case PhantomPrint:
                    terminal.printOutput(data, from: position - event.length,
                                         runs: UnsafeBufferPointer(start: event.runs, count: event.count),
                                         activeBuffer: &activeBuffer)
                case PhantomExecute:
                    if (10...12).contains(event.code) {
                        terminal.cmdLineFeedBasic(activeBuffer: &activeBuffer)
                    } else {
                        dispatchExecute(code: UInt8(event.code), terminal)
                    }
                case PhantomEscape:
                    dispatchEsc(collect: copy(event), code: UInt8(event.code), terminal)
                case PhantomControl:
                    if terminal.moveCursorRun(event, input: input, position: &position) { break }
                    if event.code == 0x6d { _parsColonMask = event.colons }
                    if event.code == 0x6d && event.length == 0,
                       terminal.printStyled(data, input: input, position: &position, first: event,
                                            runs: &stream.styles, activeBuffer: &activeBuffer) {
                        break
                    }
                    let parameters = CsiParameters(base: event.parameters!, count: event.count)
                    dispatchCsi(code: UInt8(event.code), pars: parameters, collect: copy(event), terminal)
                case PhantomHook:
                    handler = nil
                    if let base = event.parameters {
                        let parameters = CsiParameters(base: base, count: event.count)
                        let collected = copy(event)
                        let code = UInt8(event.code)
                        handler = dispatchDcs(collect: collected, code: code, pars: parameters, terminal)
                        handler?.hook(collect: collected, parameters: parameters, flag: code)
                    }
                case PhantomData:
                    handler?.put(data: data.extracting((position - event.length)..<position).copiedBytes()[...])
                case PhantomUnhook:
                    handler?.unhook()
                    handler = nil
                case PhantomOsc:
                    dispatchOsc(code: event.code, data: copy(event)[...], terminator: event.terminator, terminal)
                case PhantomApc:
                    dispatchApc(command: UInt8(event.code), content: copy(event)[...], terminal)
                case PhantomInvalid:
                    terminal.log("SwiftTerm: Invalid control byte \(event.code) at \(position - 1)")
                default:
                    break
                }
                if event.reset_after { terminal.printStateReset() }
            }
        }
        phantom_parser_finish(stream.raw)
        // An in-band reset, including one from a nested callback, invalidates
        // the outer stream and its DCS handler.
        if serial == resetSerial {
            saved = stream
            activeDcsHandler = handler
        }
    }
}
