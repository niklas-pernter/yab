#if PHANTOM_RUST
import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomSearchTests {
    typealias Entry = (owner: Browser, tab: Tab, space: UUID?)

    private func window() -> Browser {
        _ = NSApplication.shared
        return Browser(windowID: UUID())
    }

    private func close(_ browser: Browser) {
        browser.dismiss()
        browser.letGo()
        browser.dozing?.invalidate()
        browser.stuck.timer?.invalidate()
        browser.pressure?.cancel()
    }

    private func pool(_ browser: Browser, count: Int = 16) -> [Entry] {
        let store = WKWebsiteDataStore.nonPersistent()
        let space = UUID()
        return (0..<count).map { slot in
            let tab = Tab(later: store, factory: .webKitOnly)
            let title = slot.isMultiple(of: 5) ? "Café 🧰 δelta" : "Session \(slot)"
            tab.restore(url: URL(string: "https://docs.\(slot).test/fixture/Case")!, title: title)
            tab.homeTitle = slot == 0 ? "Inbox" : nil
            tab.touch(at: Date(timeIntervalSince1970: Double(slot / 2)))
            return (browser, tab, slot.isMultiple(of: 3) ? space : nil)
        }
    }

    @Test func bothGroupsKeepTiesAndNamedFlagOutsideVisibleResults() throws {
        let browser = window()
        defer { close(browser) }
        let entries = pool(browser)
        entries[0].tab.name = "Fixture"
        let queries = ["fixture", "fixture/case", "/fixture", "case", "test", "docs.test", "docs 1",
                       "caf", "elta", "sess", "session 1", "inbox", "!", "/", ".", "x", "1 1"]
        for q in queries {
            let actual = PhantomTabName.matches(q, in: browser, pool: entries)
            let expected = browser.swiftPageMatches(q, pool: entries)
            #expect(actual.named == expected.named, "\(q)")
            #expect(actual.rows.map(\.tab) == expected.rows.map(\.tab), "\(q)")
            #expect(actual.rows.map(\.space) == expected.rows.map(\.space))
            #expect(actual.rows.map(\.key) == expected.rows.map(\.key))
        }
        let hits = PhantomTabName.matches("fixture", in: browser, pool: entries)
        #expect(hits.rows.count == 6)
        #expect(hits.named)
        #expect(!hits.rows.contains { $0.tab == entries[0].tab.id })
        #expect(!PhantomTabName.matches("/fixtur", in: browser, pool: Array(entries.dropFirst())).named)
    }

    @Test func changedNamesAddressesAndReusedIDsCannotLeakOldMatches() throws {
        let browser = window()
        defer { close(browser) }
        let tab = try #require(pool(browser, count: 1).first?.tab)
        func found(_ q: String) -> Bool {
            PhantomTabName.matches(q, in: browser, pool: [(browser, tab, nil)]).named
        }
        #expect(found("inbox"))
        let old = tab.fieldName
        #expect(found("caf"))
        #expect(tab.fieldName === old)
        tab.homeTitle = "Release"
        #expect(found("release"))
        #expect(!found("inbox"))
        tab.name = "Runner"
        #expect(found("runner"))
        tab.name = nil
        #expect(!found("runner"))
        tab.restore(url: URL(string: "https://changed.test/café")!, title: "New project")
        #expect(found("project changed"))
        #expect(!found("docs"))
        #expect(!found("caf"))
        let replacement = Tab(id: tab.id, later: tab.store, factory: .webKitOnly)
        replacement.restore(url: URL(string: "https://another.test/")!, title: "Different")
        #expect(!PhantomTabName.matches("project", in: browser, pool: [(browser, replacement, nil)]).named)
    }

    @Test func fieldReusesOnlyAppendOnlyQueriesAndUsesTheCurrentRowEveryTime() {
        let browser = window()
        defer { close(browser) }
        var entries = pool(browser, count: 48)
        let query = browser.query
        func check(_ text: String) {
            query.typed = text
            let needle = text.trimmingCharacters(in: .whitespaces).lowercased()
            let walk = query.openPageWalk(privately: false)
            walk.begin(capacity: entries.count)
            for entry in entries {
                walk.append(entry.tab, space: entry.space, here: entry.space == nil, needle: needle)
            }
            let result = walk.finish(needle)
            let expected = browser.swiftPageMatches(needle, pool: entries)
            #expect(result.named == expected.named)
            #expect(result.rows.map(\.tab) == expected.rows.map(\.tab))
            #expect(result.rows.map(\.space) == expected.rows.map(\.space))
            #expect(result.rows.map(\.key) == expected.rows.map(\.key))
        }
        check("S")
        let first = query.pageWalk
        check("Se")
        check("Ses")
        entries[0].tab.name = "Session 0"
        entries[1].tab.touch(at: Date(timeIntervalSince1970: 500))
        entries[3].space = nil
        check("Ses")
        entries.reverse()
        check("Session ")
        check("Session 1")
        #expect(query.pageWalk === first)
        check("Session")
        #expect(query.pageWalk !== first)
        let before = query.pageWalk
        check("fixture")
        #expect(query.pageWalk !== before)
        let normal = query.pageWalk
        let privateWalk = query.openPageWalk(privately: true)
        #expect(privateWalk !== normal)
        query.typed = "fixtureé"
        #expect(query.pageWalk == nil)
        check("/")
        check("/ses")
        query.typed = ""
        #expect(query.pageWalk == nil)
    }

    @Test func aFinishedPassReleasesNamesBeforeTheNextKey() {
        let browser = window()
        defer { close(browser) }
        let item = pool(browser, count: 1)[0]
        browser.query.typed = "inbox"
        let walk = browser.query.openPageWalk(privately: false)
        walk.begin(capacity: 1)
        walk.append(item.tab, space: nil, here: true, needle: "inbox")
        _ = walk.finish("inbox")
        weak var name = item.tab.fieldName
        #expect(name != nil)
        item.tab.fieldName = nil
        #expect(name == nil)
        browser.editing = false
        #expect(browser.query.pageWalk == nil)
    }

    @Test func savedNamesMatchTreeOrderAndDeduplicateAfterMatching() {
        let first = Bookmark(title: "Project Café", url: "https://www.docs.test/")
        var later = first
        later.title = "Second name"
        later.url = "https://docs.test/"
        let other = Bookmark(title: "Cafe\u{301} 東京 δelta", url: "https://two.test/second")
        let roots: [Bookmark] = [.folder("Projects", [first, .folder("Nested", [other])]), later,
                                 Bookmark(title: "Second", url: "file:///Users/test")]
        let index = PhantomSavedPages(roots)
        for query in ["", "p", "second", "test", "www", "doc", "docs two", "do do", "ca", "cafe", "elta", "!", "test...proj"] {
            let expected = Browser.savedPageRows(in: roots, matching: query)
            let actual = index.matches(query)
            #expect(actual.map(\.url) == expected.map(\.url), "\(query)")
            #expect(actual.map(\.title) == expected.map(\.title))
            #expect(actual.map(\.key) == expected.map(\.key))
        }
        #expect(!PhantomField.supports("café"))
        #expect(!PhantomField.supports("\r\n"))
        #expect(PhantomSavedPages([]).matches("a").isEmpty)
    }

    @Test func savedMatchesExcludeOpenTabsAndSuppressOnlyOverlappingPlaces() {
        let roots = [
            Bookmark(title: "Project one", url: "https://www.docs.test/"),
            Bookmark(title: "Project two", url: "https://two.test/"),
            Bookmark.folder("nested", [Bookmark(title: "Second alias", url: "https://docs.test/")])
        ]
        let index = PhantomSavedPages(roots)
        let places = ["https://two.test/", "https://third.test/", "https://docs.test/"].map { raw in
            let url = URL(string: raw)!
            return Suggestion(key: History.key(for: url), title: raw, url: url, kind: .visited)
        }
        // The same bookmark revision is queried from windows with different
        // open tabs. An excluded bookmark must not suppress a history row.
        for blocked in [Set([places[2].key]), Set<String>(), Set([places[0].key]), Set<String>()] {
            for text in ["p", "project two", "docs", "second", "!!", "test", "project absent", "p"] {
                let saved = Browser.savedPageRows(in: roots, matching: text).filter { !blocked.contains($0.key) }
                let keys = Set(saved.map(\.key))
                let found = saved + places.filter { !keys.contains($0.key) }
                let match = index.matches(text, excluding: blocked, among: places)
                #expect(match.saved == saved, "\(text)")
                #expect(match.found == found, "\(text)")
            }
        }
    }

    @Test func editingBookmarksInvalidatesSearchImmediately() {
        let books = Bookmarks.shared
        let old = books.roots
        defer { books.replaceAll(with: old) }
        let node = Bookmark(title: "Previous", url: "https://test.invalid/")
        books.replaceAll(with: [node])
        #expect(books.pageMatches("prev").count == 1)
        books.update(node.id, title: "Current", url: nil)
        #expect(books.pageMatches("prev").isEmpty)
        #expect(books.pageMatches("curr").count == 1)
        books.remove(node.id)
        #expect(books.pageMatches("curr").isEmpty)
    }

    @Test func batchedAndIndividualScoresAgreeInBothCatalogs() {
        let browser = window()
        let original = browser.prefs.menuCommands
        defer { browser.prefs.menuCommands = original; close(browser) }
        let tab = pool(browser, count: 1)[0].tab
        browser.lay([tab])
        browser.activeID = tab.id
        let queries = ["", "t", "  ne", "new tab", "newtab", "new ter", "terminal", "shell", "Top", "sf", "ny",
                       "toolbar", "show url", "bug", "report a bu", "private\ttab", "⌘", "import yab passwords…",
                       "ReLoAd...", "close tabs above", "open  mail", "close", "tabs left", "debugger", "foo\r\nbar"]
        for expanded in [false, true] {
            browser.prefs.menuCommands = expanded
            let available = Command.allCases.filter { $0.available(in: browser) }
            for query in queries + available.map({ $0.title(in: browser) }) {
                let expected = available.compactMap { c in c.score(query, in: browser).map { (c, $0) } }
                let actual = Command.fieldMatches(query, in: browser)
                #expect(actual.map(\.0) == expected.map(\.0), "\(query), expanded \(expanded)")
                #expect(actual.map(\.1) == expected.map(\.1), "\(query), expanded \(expanded)")
            }
        }
    }
}
#endif
