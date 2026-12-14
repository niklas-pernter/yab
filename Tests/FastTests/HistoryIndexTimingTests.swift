import Combine
import Foundation
import Testing
@testable import Fast

/// History's index is made off the main thread a moment after the last
/// change (docs/main-thread-budget.md): a page load among tens of thousands
/// of places neither lists them all nor copies them on the main thread, and
/// the index still ends up holding what was added, never an older one.
@MainActor struct HistoryIndexTimingTests {
    private func big(_ count: Int) -> History {
        let now = Date()
        return History((0..<count).map { index in
            Visit(url: "https://bulk\(index % 300).example/page-\(index)", key: "bulk\(index % 300).example/page-\(index)",
                  title: "Bulk page \(index)", count: 1 + index % 5, last: now.addingTimeInterval(-Double(index) * 60), typed: nil)
        })
    }

    private func ready(_ history: History) async {
        var waits: AnyCancellable?
        await withCheckedContinuation { (done: CheckedContinuation<Void, Never>) in
            waits = history.indexReady.first().sink { _ in done.resume() }
        }
        waits?.cancel()
    }

    /// Run alone with YAB_HISTORY_BENCH=1. Include the debounce in elapsed
    /// time and measure CPU separately, across both the main and worker threads.
    @Test func indexingDuringBrowsingWhenRequested() async {
        guard ProcessInfo.processInfo.environment["YAB_HISTORY_BENCH"] == "1" else { return }
        let history = big(20_000)
        let began = ContinuousClock.now
        let cpu = clock()
        for n in 0..<20 {
            let url = URL(string: "https://notes.example/page-\(n)")!
            history.record(url, title: "Project summary \(n)")
            await ready(history)
            #expect(history.suggestions(for: "notes.example/page-\(n)").first?.url == url)
        }
        let spent = Double(clock() - cpu) / Double(CLOCKS_PER_SEC)
        print("20 history updates, 20,000 places, elapsed \(began.duration(to: .now)), process CPU \(spent)s")
    }

    @Test func aPlaceVisitedNowIsFoundOnceTheIndexIsBack() async {
        let history = big(5_000)
        history.record(URL(string: "https://zebrafish.example/tank")!, title: "Zebrafish tank")
        // Asked at once, the index is on its way: the last one answers,
        // without the place just visited.
        #expect(!history.isIndexing)
        #expect(history.suggestions(for: "zebraf").isEmpty)
        await ready(history)
        #expect(history.suggestions(for: "zebraf").first?.key.hasPrefix("zebrafish.example") == true)
    }

    /// A page loaded, or a tab's title changing, emptied the field's places
    /// until the index was made again, most of a second with a big history,
    /// and the search took Return's row. The places stay meanwhile.
    @Test func placesStayWhileTheIndexIsMadeAgain() async {
        let history = big(5_000)
        let before = history.suggestions(for: "bulk1").map(\.key)
        #expect(!before.isEmpty)
        history.record(URL(string: "https://zebrafish.example/tank")!, title: "Zebrafish tank")
        #expect(history.suggestions(for: "bulk1").map(\.key) == before)
        history.retitle(URL(string: "https://bulk7.example/page-7")!, title: "Renamed")
        #expect(history.suggestions(for: "bulk1").map(\.key) == before)
        await ready(history)
        #expect(history.suggestions(for: "bulk1").map(\.key) == before)
    }

    /// Something forgotten is never offered from the last index.
    @Test func aForgottenPlaceIsNotOfferedWhileTheIndexIsMadeAgain() async {
        let history = big(5_000)
        guard let first = history.suggestions(for: "bulk1").first?.key else { Issue.record("no rows"); return }
        history.forget(first)
        #expect(history.isIndexing)
        #expect(!history.suggestions(for: "bulk1").contains { $0.key == first })
        await ready(history)
        #expect(!history.suggestions(for: "bulk1").contains { $0.key == first })
    }

    @Test func manyChangesInARowMakeOneIndexWithAllOfThem() async {
        let history = big(5_000)
        var sent = 0
        let counting = history.indexReady.sink { sent += 1 }
        defer { counting.cancel() }
        for n in 0..<20 { history.record(URL(string: "https://quick\(n).example/")!, title: "Quick \(n)") }
        await ready(history)
        // Give a stray second build time to land, if there were one.
        try? await Task.sleep(nanoseconds: 300_000_000)
        #expect(sent == 1)
        #expect(history.suggestions(for: "quick19").first?.key == "quick19.example")
    }

    @Test func editsMatchAFreshIndexAcrossHostsPathsTitlesAndBookmarks() async {
        let history = big(3_000)
        let old = URL(string: "https://bulk7.example/page-7")!
        let fresh = URL(string: "https://notes.example/work")!
        let marks = [Bookmark.site("Old bookmark", old), .site("New bookmark", fresh)]
        history.keep(bookmarks: marks, revision: 1)
        _ = history.suggestions(for: "bulk")
        history.typedIn(old)
        history.retitle(old, title: "Café window")
        history.record(fresh, title: "First draft")
        await ready(history)

        func compare() {
            let rebuilt = History(history.visits(since: .distantPast))
            rebuilt.keep(bookmarks: marks, revision: 1)
            let now = Date()
            for text in ["bul", "bulk7", "bulk7.example/page-7", "bulk page 7", "café win",
                         "notes", "notes.example/w", "first dra", "revised", "bookmark", "example"] {
                for limit in [1, 5, 40] {
                    #expect(history.suggestions(for: text, limit: limit, now: now)
                            == rebuilt.suggestions(for: text, limit: limit, now: now), "\(text), limit \(limit)")
                }
            }
        }
        compare()
        history.retitle(fresh, "Revised copy")
        history.record(old, title: "Revised page")
        await ready(history)
        compare()

        // Enough distinct pages to fold the edits back into the sorted lists.
        for n in 0..<70 {
            history.record(URL(string: "https://notes.example/work-\(n)")!, title: "Revised document \(n)")
        }
        await ready(history)
        compare()
    }

    @Test func forgettingWhileAnEditIsPendingCannotBringThePageBack() async {
        let history = big(3_000)
        let page = URL(string: "https://notes.example/work")!
        history.record(page, title: "Private draft")
        await ready(history)
        #expect(history.suggestions(for: "private dra").first?.url == page)
        history.retitle(page, "Revised draft")
        history.forget(History.key(for: page))
        history.record(URL(string: "https://notes.example/new")!, title: "New document")
        #expect(history.suggestions(for: "private dra").isEmpty)
        await ready(history)
        #expect(history.suggestions(for: "revised dra").isEmpty)
        #expect(history.suggestions(for: "notes.example/w").isEmpty)
        #expect(history.suggestions(for: "notes.example/n").first?.title == "New document")
    }

    @Test func recentMenuMatchesAFullScanAfterVisitsRenamesAndRemoval() {
        let history = big(3_000)
        let page = URL(string: "https://notes.example/work")!
        let original = history.recent()
        history.typedIn(page)
        #expect(history.recent() == original)
        history.record(page, title: "Draft")
        #expect(history.recent().map(\.url) == [page] + original.prefix(7).map(\.url))
        history.retitle(page, "Published")
        #expect(history.recent().first?.title == "Published")
        history.record(original[3].url, title: "Visited again")
        #expect(history.recent() == History(history.visits(since: .distantPast)).recent())
        history.forget(History.key(for: page))
        #expect(history.recent() == History(history.visits(since: .distantPast)).recent())
        #expect(history.recent().last == original.last)
    }

    @Test func aFutureVisitReturningToTodayCanDropOutOfRecent() {
        let future = Date().addingTimeInterval(3600)
        let places = (0..<9).map { index in
            Visit(url: "https://sample.example/\(index)", key: "sample.example/\(index)",
                  title: "Page \(index)", count: 1, last: future.addingTimeInterval(-Double(index)))
        }
        let history = History(places)
        #expect(history.recent().first?.title == "Page 0")
        history.record(URL(string: places[0].url)!, title: "Today")
        #expect(history.recent().map(\.key) == places.dropFirst().map(\.key))
    }

    @Test func forgettingDropsAPlaceFromFrequentAtOnce() {
        let now = Date()
        let history = History((0..<12).map { index in
            Visit(url: "https://often\(index).example/", key: "often\(index).example", title: "Often \(index)",
                  count: 40 - index, last: now, typed: nil)
        })
        #expect(history.frequent(8, now: now).contains { $0.key == "often0.example" })
        history.forget("often0.example")
        #expect(!history.frequent(8, now: now).contains { $0.key == "often0.example" })
    }
}
