import Foundation
import Testing
@testable import Fast

@MainActor struct HistoryPersistenceTests {
    @Test func typedSignInStepsAndTheirTitlesStayOutOfHistory() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: folder) }
        let file = folder.appendingPathComponent("history.json")
        let history = History(file: file)
        let page = URL(string: "https://notes.example/work")!
        history.record(page, title: "Notes")
        for query in ["login_hint=person", "client_id=app&redirect_uri=here", "code=123&state=xyz"] {
            let callback = URL(string: "https://notes.example/return?\(query)")!
            history.typedIn(callback)
            history.record(callback, title: "Sign in")
            // History keys omit the query. A delayed title must not rename
            // an ordinary visit that shares the callback's path.
            let samePath = URL(string: page.absoluteString + "?" + query)!
            history.typedIn(samePath)
            history.retitle(samePath, title: "Signing in")
            history.retitle(samePath, "Signed in")
        }
        #expect(history.suggestions(for: "notes.example/return").isEmpty)
        #expect(history.title(of: page) == "Notes")
        let search = URL(string: "https://notes.example/search?code=swift")!
        history.typedIn(search)
        await history.flush()
        let rows = try JSONDecoder().decode([Visit].self, from: Data(contentsOf: file))
        #expect(!rows.contains { $0.key == "notes.example/return" })
        #expect(rows.first { $0.key == "notes.example/work" }?.typed == nil)
        #expect(rows.first { $0.url == search.absoluteString }?.typed == 1)
        #expect(History(file: file).title(of: page) == "Notes")
    }

    @Test func importedHistorySurvivesRestartAndForgetting() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: folder) }
        let file = folder.appendingPathComponent("history.json")
        let now = Date()
        let places = (0..<3_100).map { index in
            Chromium.Place(url: URL(string: "https://import.example/page-\(index)")!, title: "Page \(index)",
                           count: index + 1, typed: index % 3 + 1, last: now.addingTimeInterval(-Double(index)))
        }
        let history = History(file: file)
        history.take(History.gather(places))
        await history.flush()
        let reopened = History(file: file)
        #expect(reopened.everything().count == 3_100)
        #expect(reopened.title(of: places.last!.url) == "Page 3099")
        let rows = try JSONDecoder().decode([Visit].self, from: Data(contentsOf: file))
        #expect(rows.first(where: { $0.url == places.last!.url.absoluteString })?.typed == 1)
        reopened.forget("import.example/page-3099")
        await reopened.flush()
        #expect(History(file: file).everything().count == 3_099)
        reopened.forget()
        await reopened.flush()
        #expect(History(file: file).everything().isEmpty)
    }

    @Test func olderFilesWithDuplicateKeysStillLoad() throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: folder) }
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let file = folder.appendingPathComponent("history.json")
        let old = Visit(url: "https://same.example/", key: "same.example", title: "Old", count: 1,
                        last: Date(timeIntervalSince1970: 1), typed: nil)
        var recent = old
        recent.title = "Recent"
        recent.last = Date(timeIntervalSince1970: 2)
        try JSONEncoder().encode([old, recent]).write(to: file)
        #expect(History(file: file).title(of: URL(string: old.url)!) == "Recent")
    }
}
