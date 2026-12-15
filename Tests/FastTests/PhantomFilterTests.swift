#if PHANTOM_RUST
import XCTest
@testable import Fast

final class PhantomFilterTests: XCTestCase {
    private func compare(_ texts: [String], trusted: Set<Int> = [], perList: Int = Filters.perList,
                         cap: Int = Filters.cap, file: StaticString = #filePath, line: UInt = #line) throws {
        let actual = try XCTUnwrap(PhantomFilters.render(texts, trusted: trusted, perList: perList, cap: cap), file: file, line: line)
        let rules = Filters.convert(texts, trusted: trusted)
        let expected = Filters.lists(rules, perList: perList, cap: cap)
        XCTAssertEqual(actual.rules, rules.count, file: file, line: line)
        XCTAssertEqual(actual.exceptions, rules.exceptions.count, file: file, line: line)
        XCTAssertEqual(actual.skipped, rules.skipped, file: file, line: line)
        XCTAssertTrue(actual.hidingSites.utf8.elementsEqual(rules.hidingSites.sorted().joined(separator: "\n").utf8), file: file, line: line)
        XCTAssertEqual(actual.skips, rules.skips, file: file, line: line)
        XCTAssertEqual(actual.split?.left, expected?.left, file: file, line: line)
        XCTAssertEqual(actual.split?.hiding, expected?.hiding, file: file, line: line)
        XCTAssertEqual(actual.split?.lists.count, expected?.lists.count, file: file, line: line)
        for (index, pair) in zip(actual.split?.lists ?? [], expected?.lists ?? []).enumerated() {
            let (a, b) = pair
            guard !a.utf8.elementsEqual(b.utf8) else { continue }
            let at = zip(a.utf8, b.utf8).prefix(while: ==).count
            func sample(_ s: String) -> String { String(decoding: s.utf8.dropFirst(max(0, at - 60)).prefix(140), as: UTF8.self) }
            XCTFail("List \(index) differs at byte \(at), got \(sample(a)), expected \(sample(b))", file: file, line: line)
            break
        }
    }

    func testNetworkGrammar() throws {
        let patterns = ["||UPPER.Example^", "||a.example:80/x^", "||bad^", "|https://", "|", "*", "x",
                        "*ad*.js|", "foo^|", "/images/a+b^end", "/regexp/", "/foo/$", "a?b$=c", "a\\\"~\u{3}x", ""]
        let options = ["", "third-party", "~3p", "1p,3p", "match-case,IMPORTANT", "script,webrtc", "~webrtc",
                       "~image,~font", "image,css,media,object,websocket,beacon,xhr,popup", "subdocument,script",
                       "doc", "frame,doc", "all,3p", "script,~image", "webrtc", "ghide", "elemhide",
                       "domain=A.test|z.test|a.test", "domain=~Z.test", "from=~a.test|b.test",
                       "domain=a.*|a.test,ghide", "reason=foo", "script,", "redirect=noop", "all,domain=a.test"]
        for prefix in ["", "@@"] {
            let lines = patterns.flatMap { pattern in
                options.map { prefix + pattern + ($0.isEmpty ? "" : "$" + $0) }
            }
            try compare([lines.joined(separator: "\r\n")])
        }
    }

    func testAcrossSourcesAndCaps() throws {
        let first = """
        !header
        0.0.0.0 ADS.example
        localhost
        ::1 localhost.localdomain
        127.0.0.1 other.example # hosts
        ||ads.example^
        ||another.example^$important
        ||a.example^$3p
        @@||a.example^$doc
        site.test,other.test##.box
        sub.other.test#@#.box
        ~Spared.test##.generic
        z.test#@#.generic
        ##.ad
        ##.hide
        ##.abc:has-text(広告)
        ##input[value="##"]
        """
        let second = """
        ||ads.example^$badfilter
        @@||site.test^$ghide
        @@||site.test^$ehide
        #@#.hide
        ##.generic
        z.test##.abc
        a.test,~b.test##.abc
        a.test#?#.abc
        """
        for size in [3, 4, 8, 10, 14, 100] {
            for cap in [0, size, size * 2, size * 4] {
                try compare(["", first, second, first], perList: size, cap: cap)
            }
        }
        try compare([])
        try compare(["||a.example^$3p,important"], perList: 4)
        try compare(["@@||a.example^", "@@||b.example^"], perList: 4)
        try compare(["##.ad", "@@||a.example^$document"])
    }

    func testTrustedSkipsAndCancellation() throws {
        let link = "||t.cfjump.com/*^Url=http$doc,urlskip=?Url"
        let blocked = "||track.example^$doc,urlskip=?to"
        let texts = [blocked, link, link, blocked + ",badfilter"]
        try compare(texts, trusted: [0, 1, 2])
        XCTAssertEqual(try XCTUnwrap(PhantomFilters.render(texts, trusted: [0, 1, 2])).skips.count, 1)
        XCTAssertEqual(try XCTUnwrap(PhantomFilters.render(texts, trusted: [0])).skips.count, 0)
    }

    func testCompatibilityConversion() throws {
        let texts = ["||example.test^$reason=café", "##.ad"]
        XCTAssertNil(PhantomFilters.render(texts))
        let regular = Filters.convert(texts)
        XCTAssertEqual(Filters.render(texts).split?.lists, Filters.lists(regular)?.lists)
        XCTAssertEqual(Filters.render(texts, includeChromium: true).companion?.blocks, regular.blocks)
    }

    func testDefaultSubscriptions() throws {
        let env = ProcessInfo.processInfo.environment
        guard let folder = env["SHIELD_LISTS"] else { throw XCTSkip("SHIELD_LISTS not set") }
        let sources = Shield.sources
        let texts = [Shield.base] + (try sources.map { try String(contentsOfFile: "\(folder)/\($0.name).txt", encoding: .utf8) })
        let trusted = Set(sources.indices.filter { Shield.trusts(sources[$0].name) }.map { $0 + 1 })
        try compare(texts, trusted: trusted)
        guard env["YAB_SHIELD_BENCH"] == "1" else { return }

        // Compare both paths inside one optimized executable after the parity run.
        func timed(native: Bool) throws -> Double {
            try autoreleasepool {
                let start = CFAbsoluteTimeGetCurrent()
                let split: Filters.Split
                if native {
                    split = try XCTUnwrap(PhantomFilters.render(texts, trusted: trusted)?.split)
                } else {
                    let rules = Filters.convert(texts, trusted: trusted)
                    split = try XCTUnwrap(Filters.lists(rules))
                    _ = rules.hidingSites.sorted().joined(separator: "\n")
                }
                let elapsed = (CFAbsoluteTimeGetCurrent() - start) * 1000
                XCTAssertFalse(split.lists.isEmpty)
                return elapsed
            }
        }
        var before = [Double](), after = [Double]()
        for index in 0..<5 {
            if index.isMultiple(of: 2) { before.append(try timed(native: false)) }
            after.append(try timed(native: true))
            if !index.isMultiple(of: 2) { before.append(try timed(native: false)) }
        }
        print("SHIELD_BENCH conversion ms before \(before.map { Int($0.rounded()) }) Rust \(after.map { Int($0.rounded()) })")
    }
}
#endif
