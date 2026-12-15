"""Build a read-only Swift compiler overlay for the pinned SwiftTerm sources."""
import hashlib
import json
from pathlib import Path
import sys

SCANNER = "77a2df118c98e875cf91e18567c5accb5c48290d648a3c5a8bbaa296282b8777"
LIST = "4f4e2e1bbf7adbde4b542670b688adad189cedea7519dbf38526fdeab0e03498"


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


def prepare(scratch):
    root = scratch.resolve() / "checkouts/SwiftTerm/Sources/SwiftTerm"
    files = {"CircularList.swift": ring(checked(root / "CircularList.swift", LIST)),
             "ByteRunScanner.swift": scanner(checked(root / "ByteRunScanner.swift", SCANNER))}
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
    print(prepare(Path(sys.argv[1])))
