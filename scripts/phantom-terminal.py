"""Build a read-only Swift compiler overlay for the pinned SwiftTerm sources."""
import hashlib
import json
from pathlib import Path
import sys

SCANNER = "77a2df118c98e875cf91e18567c5accb5c48290d648a3c5a8bbaa296282b8777"
LIST = "4f4e2e1bbf7adbde4b542670b688adad189cedea7519dbf38526fdeab0e03498"
STATUS = "765d90f28ea6f57d1882f186893754f2b37ae8fd9736e80dc0385967e1e5337a"
PARSER = "2f44ba4e0fd7bb0b4f3a7f3c46e9bf4c23302098461cce3523bd819403031992"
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
    # SwiftTerm owns 24 inline Int slots. A rejected fast path restores
    # the single zero that the normal streaming parser expects at ESC.
    return "import PhantomTabs\n" + source + """
extension CsiParameterStorage {
    @inline(__always)
    mutating func decodeWhole(_ input: UnsafePointer<UInt8>, count size: Int) -> PhantomCSI {
        let result = withElements { phantom_csi(input, size, $0, Self.capacity) }
        count = result.length == 0 ? 1 : result.count
        return result
    }
}
"""


def parser(source):
    i = source.index("    /// The length of the CSI sequence at")
    j = source.index("    /// True when the tail of an accumulated OSC", i)
    source = source[:i] + source[j:]
    i = source.index("                    let length = EscapeSequenceParser.simpleCsiLength(")
    j = source.index("\n                }\n            case .dcsHook:", i)
    return "import PhantomTabs\n" + source[:i] + """                    let result = data.withUnsafeBufferPointer { input in
                        pars.decodeWhole(input.baseAddress!.advanced(by: i), count: input.count - i)
                    }
                    if result.length > 0 {
                        let end = i + result.length - 1
                        if result.prefix { collect.append(data[i + 2]) }
                        for index in (i + result.intermediate)..<end { collect.append(data[index]) }
                        parsColonMask = result.colons
                        let final = data[end]
                        if final == 0x6d { _parsColonMask = parsColonMask }
                        pars.withView { view in
                            dispatchCsi(code: final, pars: view, collect: collect, terminal)
                        }
                        transition = (transition & 0xf0) | ParserState.ground.rawValue
                        consumed = result.length
                    }""" + source[j:]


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


def prepare(scratch, reference_store=False):
    root = scratch.resolve() / "checkouts/SwiftTerm/Sources/SwiftTerm"
    files = {"CircularList.swift": ring(checked(root / "CircularList.swift", LIST)),
             "ByteRunScanner.swift": scanner(checked(root / "ByteRunScanner.swift", SCANNER)),
             "CsiParameters.swift": parameters(checked(root / "CsiParameters.swift", PARAMETERS)),
             "EscapeSequenceParser.swift": parser(checked(root / "EscapeSequenceParser.swift", PARSER)),
             "ProgramStatus.swift": status(checked(root / "ProgramStatus.swift", STATUS), reference_store)}
    digest = hashlib.sha256("".join(files.values()).encode()).hexdigest()[:20]
    folder = scratch.resolve() / "phantom-terminal" / digest
    folder.mkdir(exist_ok=True, parents=True)
    roots = []
    for name, content in files.items():
        target = folder / name
        if not target.exists() or target.read_text() != content:
            target.write_text(content)
        roots.append({"type": "file", "name": str(root / name), "external-contents": str(target)})
    overlay = folder / "overlay.json"
    body = json.dumps({"version": 0, "use-external-names": False, "roots": roots})
    if not overlay.exists() or overlay.read_text() != body:
        overlay.write_text(body)
    return overlay


if __name__ == "__main__":
    print(prepare(Path(sys.argv[1]), reference_store="--reference-store" in sys.argv[2:]))
