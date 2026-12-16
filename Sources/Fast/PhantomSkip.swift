#if PHANTOM_RUST
import Foundation
import PhantomTabs

enum PhantomSkip {
    // The native parser uses Character boundaries. Keep multi-scalar
    // graphemes, including CRLF, on that path.
    static func supports(_ text: String) -> Bool {
        text.utf8.allSatisfy { $0 < 128 } && !text.contains("\r\n")
    }

    private static func slice(_ text: String, _ span: PhantomText) -> Substring {
        let start = text.utf8.index(text.startIndex, offsetBy: span.start)
        let end = text.utf8.index(start, offsetBy: span.length)
        return text[start..<end]
    }

    static func parts(_ line: String) -> (exception: Bool, pattern: Substring, options: [(name: String, value: Substring?)])? {
        let bytes = Array(line.utf8)
        let capacity = 1 + bytes.lazy.filter { $0 == 44 }.count
        var fields = [PhantomSkipOption](repeating: PhantomSkipOption(), count: capacity)
        let parsed = phantom_skip_parts(bytes, bytes.count, &fields, capacity)
        guard parsed.count > 0 else { return nil }
        let options = fields.prefix(parsed.count).map {
            (name: String(slice(line, $0.name)), value: $0.value.present ? slice(line, $0.value) : nil)
        }
        return (parsed.exception, slice(line, parsed.pattern), options)
    }

    static func steps(_ text: String) -> [Filters.Skipper.Step]? {
        let bytes = Array(text.utf8)
        let capacity = 1 + bytes.lazy.filter { $0 == 32 }.count
        var steps = [PhantomSkipStep](repeating: PhantomSkipStep(), count: capacity)
        let count = phantom_skip_steps(bytes, bytes.count, &steps, capacity)
        guard count > 0 else { return nil }
        var program: [Filters.Skipper.Step] = []
        program.reserveCapacity(count)
        for step in steps.prefix(count) {
            switch step.kind {
            case 0: program.append(.hash)
            case 1: program.append(.https)
            case 2: program.append(.base64)
            case 3: program.append(.safeBase64)
            case 4: program.append(.uriComponent)
            case 5: program.append(.blocked)
            case 6: program.append(.position(step.position))
            case 7:
                guard let capture = try? NSRegularExpression(pattern: String(slice(text, step.value))) else { return nil }
                program.append(.capture(capture))
            case 8: program.append(.parameter(String(slice(text, step.value))))
            default: return nil
            }
        }
        return program
    }

    /// The immutable index owns its domain strings. No pointer into a
    /// Swift array or cached rule survives its construction.
    final class Gate: @unchecked Sendable {
        private let index: OpaquePointer
        private let count: Int

        init?(_ rules: [Filters.Skip]) {
            guard rules.contains(where: { !$0.to.isEmpty || !$0.notTo.isEmpty }) else { return nil }
            var bytes: [UInt8] = []
            var entries: [PhantomSkipDomain] = []
            for (slot, rule) in rules.enumerated() {
                for domain in rule.to {
                    bytes.append(contentsOf: domain.utf8)
                    entries.append(PhantomSkipDomain(slot: slot, end: bytes.count, excluded: false))
                }
                for domain in rule.notTo {
                    bytes.append(contentsOf: domain.utf8)
                    entries.append(PhantomSkipDomain(slot: slot, end: bytes.count, excluded: true))
                }
            }
            guard let index = phantom_skip_index(bytes, bytes.count, entries, entries.count, rules.count) else { return nil }
            self.index = index
            count = rules.count
        }

        deinit { phantom_skip_free(index) }

        func candidates(_ host: String) -> ArraySlice<Int>? {
            let bytes = Array(host.utf8)
            var slots = [Int](repeating: 0, count: count)
            let n = phantom_skip_candidates(index, bytes, bytes.count, &slots, count)
            guard (0...count).contains(n) else { return nil }
            return slots.prefix(n)
        }
    }

    enum Result {
        case native, failed, value(String)
    }

    static func transform(_ step: Filters.Skipper.Step, input: String, address: (String) -> Bool) -> Result {
        let kind: UInt8
        var position = 0
        var name: [UInt8] = []
        switch step {
        case .hash: kind = 0
        case .https: kind = 1
        case .base64: kind = 2
        case .safeBase64: kind = 3
        case .uriComponent: kind = 4
        case .blocked, .capture: return .native
        case .position(let n):
            guard address(input) else { return .failed }
            position = n
            kind = 6
        case .parameter(let key):
            guard address(input) else { return .failed }
            name = Array(key.utf8)
            kind = 8
        }
        let bytes = Array(input.utf8)
        // Every space can become %20. +https can add eight bytes.
        let capacity = bytes.count * 3 + 8
        var output = [UInt8](repeating: 0, count: capacity)
        let n = phantom_skip_transform(kind, position, name, name.count, bytes, bytes.count, &output, capacity)
        if n == -2 { return .native }
        guard (0...capacity).contains(n) else { return .failed }
        return .value(String(decoding: output.prefix(n), as: UTF8.self))
    }
}
#endif
