#if PHANTOM_RUST
import AppKit
import Foundation
import WebKit
import Testing
@testable import Fast

struct PhantomSessionTests {
    private func canonical(_ shape: Session.Shape) throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        return try encoder.encode(shape)
    }

    @Test func nestedFieldsSurviveBothReaders() throws {
        let step = Session.Step(id: "parent", name: "工程 🧰", open: false, mark: "🟡", color: "indigo")
        let source = Live(source: "github.search", host: "forge.test", show: ["a", "b", ""], hidden: ["tools/client"],
                          query: "is:open repo:tools/core", days: 0)
        let live = LiveMark(key: "forge.test/tools/core/pull/10", words: .review, seen: .new, folder: UUID(),
                            yours: false, moved: true, came: Date(timeIntervalSinceReferenceDate: -0.625),
                            said: LiveSaid(text: "Check", loud: true), heard: LiveSaid(text: "", gone: true), news: false)
        let tab = Session.Entry(url: "https://forge.test/tools/core/pull/10", title: "Title 🛰️\n\t\u{1}\u{0}",
                                pin: nil, name: "A/B", seen: 43.25, kept: true, folder: "project",
                                folderName: "Build", folderOpen: false, folderPath: [step, step], folderSearch: "x",
                                folderToday: true, folderOrdinaryToday: false, folderLinked: true,
                                folderLive: source, live: live, customMark: "", folderMark: "📁", folderColor: "blue",
                                visits: Int.max, id: "identity", depth: 0.375, home: "file:///tmp/site",
                                homeTitle: "Start", shared: false, engine: "future")
        let other = Session.Entry(url: "yab://terminal", title: "Shell", pin: "", folderPath: [])
        let row = Session.Shape(tabs: [other, tab, other, tab], active: -2,
                                pairs: [.init(first: 0, second: 1, share: 0.375)], nothingInFront: false)
        let expected = try canonical(row)
        let encoded = try Session.encoded(row)
        let decoded = try JSONDecoder().decode(Session.Shape.self, from: encoded)
        #expect(try canonical(decoded) == expected)
        for data in [expected, encoded] {
            let native = try #require(PhantomStorage.decode(data))
            #expect(try canonical(native) == expected)
        }
    }

    @Test func fallbackPreservesFutureKeysAndOlderEncodings() throws {
        let input = #"{"active":0,"tabs":[{"url":"https://a.test","title":"A","pin":null,"newField":{"n":5}}]}"#
        let utf8 = Data(input.utf8)
        for data in [utf8, Data([0xef, 0xbb, 0xbf]) + utf8, try #require(input.data(using: .utf16))] {
            #expect(PhantomStorage.decode(data) == nil)
            let old = try JSONDecoder().decode(Session.Shape.self, from: data)
            let value = try Session.decoded(data)
            #expect(try canonical(value) == canonical(old))
        }
        for extra in [#""live":{"key":"x","words":"unsupported"}"#, #""live":{"key":"x","folder":"??"}"#,
                      #""folderPath":[{"id":"x"}]"#, #""folderOpen":"false""#, #""visits":1.5"#] {
            let record = #"{"active":0,"tabs":[{"url":"a","title":"A"},{"url":"b","title":"B",\#(extra)}]}"#
            let data = Data(record.utf8)
            #expect(PhantomStorage.decode(data) == nil)
            #expect(throws: (any Error).self) { try Session.decoded(data) }
        }
    }

    @Test func numericAndOptionalFieldsRoundTrip() throws {
        let raw = #"{"tabs":[{"title":"\/ \ud83d\ude80","url":"","seen":1.5e-6,"visits":-2,"kept":false,"depth":-0}],"active":-3,"pairs":[]}"#
        let decoded = try #require(PhantomStorage.decode(Data(raw.utf8)))
        #expect(decoded.tabs.first?.title == "/ 🚀")
        #expect(decoded.tabs.first?.depth?.sign == .minus)
        #expect(decoded.tabs.first?.seen == 1.5e-6)
        #expect(decoded.tabs.first?.kept == false)
        #expect(decoded.front == -3 && decoded.pairs?.isEmpty == true)
        for row in [Session.Shape(tabs: [], front: nil), Session.Shape(tabs: [], active: 0, pairs: []),
                    Session.Shape(tabs: [.init(url: "", title: "", seen: Double.leastNonzeroMagnitude,
                                               visits: Int.min, depth: Double.greatestFiniteMagnitude)], active: Int.min)] {
            let native = try #require(PhantomStorage.decode(try Session.encoded(row)))
            #expect(try canonical(row) == canonical(native))
        }
        var bad = Session.Entry(url: "", title: "")
        bad.live = LiveMark(key: "bad", came: Date(timeIntervalSinceReferenceDate: .infinity))
        #expect(throws: (any Error).self) { try Session.encoded(.init(tabs: [bad], active: 0)) }
    }

    @Test @MainActor func returningIDsRespectOtherWindowsAndSuppressedMail() throws {
        _ = NSApplication.shared
        let store = WKWebsiteDataStore.nonPersistent()
        let existing = Tab(later: store, factory: .webKitOnly)
        let free = UUID()
        func saved(_ id: UUID, url: String = "https://restore.test/") -> Session.Entry {
            Session.Entry(url: url, title: "saved", id: id.uuidString)
        }
        let entries = [saved(free), saved(free, url: MailPage.url.absoluteString), saved(free), saved(free),
                       saved(existing.id), Session.Entry(url: "file:///tmp/a", title: "test", id: "old-id")]
        let result = PhantomSessionRows.returning(entries, keyed: 1, mail: true)
        #expect(result[0]?.id != free && result[1] == nil)
        #expect(result[2]?.id == free && result[3]?.id != free)
        #expect(result[4]?.id != existing.id)
        #expect(Set(result.compactMap { $0?.id }).count == 5)
        #expect(existing.builtPage == nil)
        existing.close()
        #expect(PhantomSessionRows.returning([saved(existing.id)], keyed: 0, mail: false)[0]?.id == existing.id)
    }

    @Test func sharedWindowMergesMatchOriginalIncludingRepeatedIdentities() throws {
        func entry(_ i: Int, _ n: Int) -> Session.Entry {
            let url = "https://a.test/\((i + n) % 6)"
            let address = i % 4 == 0 ? (n % 2 == 0 ? "café" : "cafe\u{301}") : nil
            return Session.Entry(url: url, title: "visit \(i), \(n)", pin: i % 7 == 0 ? "a" : nil, seen: Double(i),
                                 kept: i % 3 == 0, folderName: "f\(n)", visits: n,
                                 id: i % 5 == 0 ? nil : String((i + n) % 11),
                                 depth: Double(n) / 80, home: address, shared: i % 8 == 0)
        }
        for n in 0..<44 {
            let list = (0..<(n % 17)).map { entry($0, n) }
            let local = (0..<(n % 31)).map { entry($0, n + 1) }
            let pairs = stride(from: -1, to: local.count + 1, by: 2).map {
                Session.Pair(first: $0, second: $0 + 1, share: 0.4)
            }
            let row = Session.Shape(tabs: local, front: n % 9 == 0 ? nil : n % 22 - 2, pairs: pairs)
            for today in [true, false] {
                let expected = KeptEverywhere.referenceJoined(row, list: list, today: today)
                let actual = KeptEverywhere.joined(row, list: list, today: today)
                #expect(actual.fresh == expected.fresh && actual.keyed == expected.keyed && actual.strays == expected.strays)
                #expect(try canonical(actual.shape) == canonical(expected.shape))
                let swapped = KeptEverywhere.replaced(row, with: list, today: today)
                #expect(try canonical(swapped) == canonical(KeptEverywhere.referenceReplaced(row, with: list, today: today)))
            }
        }
    }

    @Test func benchmarkSessionWhenRequested() throws {
        guard ProcessInfo.processInfo.environment["YAB_TAB_BENCH"] == "1" else { return }
        var entries: [Session.Entry] = []
        let parent = Session.Step(id: "tools", name: "Tools 🧰", open: true, mark: "⚡️")
        for i in 0..<512 {
            var tab = Session.Entry(url: "https://tabs.test/\(i)", title: "Session \(i)", seen: Double(i),
                                    kept: true, visits: 2, id: UUID().uuidString, depth: 0.5, engine: "webKit")
            tab.folder = "group-\(i / 16)"
            tab.folderName = "Group \(i / 16)"
            tab.folderPath = [parent]
            tab.folderOpen = i.isMultiple(of: 2)
            if i.isMultiple(of: 4) {
                tab.folderLive = Live(show: ["issues", "pulls"], hidden: ["private/tools"])
                tab.live = LiveMark(key: "item-\(i)", words: .review)
            }
            entries.append(tab)
        }
        let row = Session.Shape(tabs: entries, active: 34, pairs: [.init(first: 34, second: 35, share: 0.4)])
        let data = try JSONEncoder().encode(row)
        let read = try #require(PhantomStorage.decode(data))
        #expect(try canonical(row) == canonical(read))
        let reversed = Array(entries.reversed())
        let original = KeptEverywhere.referenceJoined(row, list: reversed, today: false)
        let joined = KeptEverywhere.joined(row, list: reversed, today: false)
        #expect(try canonical(original.shape) == canonical(joined.shape))
        func measure(_ name: String, before: () throws -> Int, after: () throws -> Int) throws {
            func time(_ f: () throws -> Int) throws -> (Double, Int) {
                let begin = DispatchTime.now().uptimeNanoseconds
                var answer = 0
                for _ in 0..<3 { answer &+= try f() }
                return (Double(DispatchTime.now().uptimeNanoseconds - begin) / 3_000_000, answer)
            }
            var previous: [Double] = [], current: [Double] = []
            for i in 0...9 {
                let swap = i.isMultiple(of: 2)
                let a = try time(swap ? after : before)
                let b = try time(swap ? before : after)
                #expect(a.1 == b.1)
                if i > 0 {
                    previous.append(swap ? b.0 : a.0)
                    current.append(swap ? a.0 : b.0)
                }
            }
            print("TAB_BENCH session-\(name) 512 tabs ms/call before=\(previous.sorted()[4]) after=\(current.sorted()[4])")
        }
        try measure("decode", before: {
            try JSONDecoder().decode(Session.Shape.self, from: data).tabs.count
        }, after: {
            try Session.decoded(data).tabs.count
        })
        try measure("encode", before: {
            try JSONEncoder().encode(row).isEmpty ? 0 : 1
        }, after: {
            try Session.encoded(row).isEmpty ? 0 : 1
        })
        try measure("join", before: {
            KeptEverywhere.referenceJoined(row, list: reversed, today: false).shape.active
        }, after: {
            KeptEverywhere.joined(row, list: reversed, today: false).shape.active
        })
    }
}
#endif
