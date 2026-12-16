#if PHANTOM_RUST
import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomRestoreTests {
    private func apply(_ plan: PhantomRestore, _ entries: [Session.Entry]) -> [Tab] {
        let store = WKWebsiteDataStore.nonPersistent()
        return entries.enumerated().compactMap { i, entry in
            guard let record = plan.returning[i] else { return nil }
            let tab = Tab(id: record.id, later: store, factory: .webKitOnly)
            tab.keptKey = plan.keptKey(at: i)
            tab.restore(url: record.url, title: entry.title)
            plan.apply(entry, at: i, to: tab)
            tab.takeHome(entry)
            return tab
        }
    }

    @Test func oneObjectPerFolderAndOneIdentityPerWindow() throws {
        let root = UUID(), key = UUID()
        let path = [Session.Step(id: root.uuidString, name: "Root", open: false, mark: "old")]
        let first = Session.Entry(url: "https://restore.test/one", title: "One", kept: true,
                                  folder: "café", folderName: "Work", folderPath: path, folderLinked: true,
                                  folderColor: "blue", visits: 12, id: key.uuidString, home: "https://restore.test/home")
        let second = Session.Entry(url: "https://restore.test/two", title: "Two", kept: true,
                                   folder: "cafe\u{301}", folderName: "Later",
                                   folderPath: [.init(id: "other", name: "Ignored")],
                                   folderLive: Live(source: "github.pulls", host: "github.com", show: LiveGitHub.shownAtFirst),
                                   folderMark: "new", id: key.uuidString)
        let parent = Session.Entry(url: "https://restore.test/three", title: "Three", kept: true,
                                   folder: root.uuidString, folderName: "Later", folderColor: "purple")
        let entries = [first, second, parent]
        let plan = PhantomRestore(entries, keyed: 1, mail: false, front: 1)
        let tabs = apply(plan, entries)
        defer { tabs.forEach { $0.close() } }
        try #require(tabs.count == 3)
        let nest = try #require(tabs[0].nest)
        #expect(nest === tabs[1].nest && nest.parent === tabs[2].nest)
        #expect(nest.name == "Work" && nest.linked && nest.live?.source == "github.pulls")
        #expect(nest.customMark == "new" && nest.color == nil)
        #expect(nest.parent?.name == "Root" && nest.parent?.open == false)
        #expect(nest.parent?.color == "purple" && nest.parent?.customMark == nil)
        #expect(tabs[0].keptKey == key && tabs[0].id != key && tabs[1].id == key)
        #expect(tabs[0].visits == 12 && tabs[0].home?.absoluteString == first.home)
        #expect(tabs.allSatisfy { $0.builtPage == nil })
    }

    @Test func malformedStepsAndAliasedParentsCannotCreateALoop() throws {
        let parent = Nest(name: "Root"), child = Nest(name: "Child")
        var nests = ["root": parent, "alias": parent, "self": child]
        let path: [Session.Step] = [
            .init(id: "too-far", name: "Skipped"), .init(id: "root", name: "New", color: "teal"),
            .init(id: "alias", name: "Ignored"), .init(id: "self", name: "Ignored"), .init(id: "middle", name: "Middle"),
        ]
        child.file(in: path, nests: &nests, update: true)
        #expect(child.chain.map(\.name) == ["New", "Middle", "Child"])
        #expect(parent.color == "teal" && parent.parent == nil)
        #expect(nests["too-far"] == nil)
    }

    @Test func todaysFoldersKeepTheirScopeAndSearchPagesKeepTheirQuery() throws {
        let entries = [
            Session.Entry(url: "https://today.test/", title: "Today", folder: "child",
                          folderPath: [.init(id: "parent", name: "Parent")], folderToday: true,
                          folderOrdinaryToday: true, folderLinked: true),
            Session.Entry(url: "https://search.test/", title: "Search", folder: "ideas", folderSearch: "some  ideas"),
            Session.Entry(url: "https://pin.test/", title: "Pin", pin: "P", kept: true, folder: "child"),
        ]
        let plan = PhantomRestore(entries, keyed: 0, mail: true)
        let tabs = apply(plan, entries)
        defer { tabs.forEach { $0.close() } }
        try #require(tabs.count == 3)
        let folder = try #require(tabs[0].nest)
        #expect(folder.ordinaryToday && !folder.fleeting && folder.linked)
        #expect(folder.parent?.ordinaryToday == true)
        #expect(tabs[1].nest?.search == "some  ideas" && tabs[1].nest?.name == "Some ideas")
        #expect(tabs[2].pin == "P" && !tabs[2].kept && tabs[2].nest == nil)
    }

    @Test func selectionUsesOriginalSlotsAndDoesNotWakeSuppressedMail() throws {
        let entries = [
            Session.Entry(url: MailPage.url.absoluteString, title: "Loose Mail"),
            Session.Entry(url: "https://pin.test/", title: "Pin", pin: "P"),
            Session.Entry(url: MailPage.url.absoluteString, title: "Pinned Mail", pin: "M"),
        ]
        let plan = PhantomRestore(entries, keyed: 0, mail: true, shared: true, front: 2)
        let tabs = apply(plan, entries)
        defer { tabs.forEach { $0.close() } }
        try #require(tabs.count == 2)
        let made = [1: tabs[0].id, 2: tabs[1].id]
        let links = Pair.restore([.init(first: 1, second: 2, share: 0.4)], made: made)
        let row = plan.parked(tabs, pairs: links, made: made)
        #expect(row.active == made[2] && row.pairs.count == 1)
        #expect(tabs.allSatisfy { $0.everywhere == $0.id })
        let disabled = PhantomRestore(entries, keyed: 0, mail: false, front: 2)
        #expect(disabled.parked([], pairs: [], made: made).active == nil)
        let shared = PhantomRestore(entries, keyed: 0, mail: true, front: -3)
        #expect(shared.parked([], pairs: [], made: [:]).sharedFront == 2)
    }
}
#endif
