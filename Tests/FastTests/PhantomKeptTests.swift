#if PHANTOM_RUST
import Foundation
import Testing
import WebKit
@testable import Fast

@Suite(.serialized) @MainActor
struct PhantomKeptTests {
    @Test func metadataMatchesTheSwiftChangeDetector() throws {
        let folder = Session.Step(id: "parent", name: "工程 🧰", open: false, mark: "🟡", color: "indigo")
        let feed = Live(source: "github.search", host: "forge.test", show: ["a", "b"], hidden: [], query: "review", days: 2)
        let base = Session.Entry(url: "https://a.test/one", title: "Local", name: "Page", kept: true,
                                 folder: "folder", folderOpen: false, folderPath: [folder], folderLive: feed,
                                 live: LiveMark(key: "one", words: .review), customMark: "📁", id: UUID().uuidString,
                                 home: "https://a.test/", engine: "webkit")
        var changed: [Session.Entry] = [base]
        func add(_ change: (inout Session.Entry) -> Void) {
            var copy = base
            change(&copy)
            changed.append(copy)
        }
        add { $0.title = "Moved"; $0.url = "https://b.test"; $0.homeTitle = "Two" }
        add { $0.seen = 10; $0.visits = 20; $0.depth = 0.5; $0.shared = true }
        add { $0.name = "New\nname\t\u{0}" }
        add { $0.kept = false; $0.pin = "" }
        add { $0.id = nil }
        add { $0.home = "https://b.test" }
        add { $0.engine = "new" }
        add { $0.folderOpen = nil }
        add { $0.folderPath = [] }
        add { $0.folderPath?[0].open = true }
        add { $0.folderLive?.hidden.append("b") }
        add { $0.live?.news = true }
        let reference = changed.map(KeptEverywhere.mark)
        let native = try changed.map { try #require(PhantomStorage.keptMarks([$0])) }
        for i in changed.indices {
            for j in changed.indices {
                #expect((native[i] == native[j]) == (reference[i] == reference[j]))
            }
        }
        #expect(KeptEverywhere.marks(changed) != KeptEverywhere.marks(Array(changed.reversed())))
    }

    private func tab(_ url: URL) -> Tab {
        let tab = Tab(later: WKWebsiteDataStore.nonPersistent(), factory: .webKitOnly)
        tab.restore(url: url, title: "Fixture")
        return tab
    }

    @Test func parkedSharedRemovalKeepsLocalTerminalAndUnaffectedSplit() throws {
        try #require(Store.testing)
        let id = UUID(), space = UUID(), was = KeptEverywhere.today
        let browser = Browser(windowID: id)
        defer {
            browser.letGo()
            KeptEverywhere.today = was
            KeptEverywhere.known[space] = nil
            Session.erase(space: space)
        }
        KeptEverywhere.today = true
        let local = tab(TerminalPage.url)
        let pages = (0..<4).map { tab(URL(string: "https://kept.test/\($0)")!) }
        let removed = Pair(first: pages[0].id, second: pages[1].id)
        let kept = Pair(first: pages[2].id, second: pages[3].id, share: 0.25)
        browser.parked[space] = Parked(tabs: pages + [local], active: pages[0].id, pairs: [removed, kept])
        var list = browser.keptList(Array(pages.dropFirst()))
        try #require(list.count == 3)
        list[0].url = "https://kept.test/replaced"
        browser.followKept(list, in: space)
        let result = try #require(browser.parked[space])
        #expect(result.active == nil && result.pairs == [kept])
        #expect(result.tabs.map(\.id) == pages.dropFirst().map(\.id) + [local.id])
        #expect(pages[0].gone && !local.gone && result.tabs.last === local)
        #expect(pages[1].pending?.absoluteString == list[0].url)
    }

    @Test func disablingMirroringKeepsAShellThatReplacedASharedPage() throws {
        try #require(Store.testing)
        let shell = tab(TerminalPage.url), page = tab(URL(string: "https://kept.test/")!)
        defer { shell.close(); page.close() }
        shell.keptKey = UUID()
        page.keptKey = UUID()
        let plan = PhantomKept.ownToday([page, shell], front: nil, pairs: [])
        #expect(plan.left.count == 1 && plan.left.first === shell)
        #expect(plan.going.count == 1 && plan.going.first === page)
        #expect(shell.keptKey == nil)
    }
}
#endif
