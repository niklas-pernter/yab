#if PHANTOM_RUST
import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor
struct PhantomParkedPageTests {
    private var look: ColumnPages.Look {
        ColumnPages.Look(tone: nil, scheme: .light, titleSize: 13, grain: 0)
    }

    @Test func prewarmingAndSlidingReuseOnlyTheSameParkedRow() {
        _ = NSApplication.shared
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        let store = WKWebsiteDataStore.nonPersistent()
        let a = Tab(later: store, factory: .webKitOnly)
        let b = Tab(later: store, factory: .webKitOnly)
        let c = Tab(later: store, factory: .webKitOnly)
        let space = Space(id: UUID(), name: "A", icon: "B", ownSignIns: false)
        let pages = PhantomParkedPages()
        var row = Parked(tabs: [a, b], active: nil, pairs: [Pair(first: a.id, second: b.id)])
        func sample(_ previous: PhantomParkedKey?) -> PhantomParkedKey {
            pages.key(row, travelling: [c], space: space, browser: browser, look: look, previous: previous)
        }
        let key = sample(nil)
        #expect(sample(key) == key)
        row.pairs = [Pair(first: b.id, second: a.id)]
        #expect(sample(key) != key)
        row.pairs = [Pair(first: a.id, second: b.id)]
        row.active = c.id
        #expect(sample(key) != key)
        row.active = nil
        let resident = Parked(tabs: [a, b, c], active: nil, pairs: row.pairs)
        #expect(pages.key(resident, travelling: [], space: space, browser: browser, look: look, previous: key) != key)
        row.tabs[0] = Tab(id: a.id, later: store, factory: .webKitOnly)
        #expect(sample(key) != key)
        #expect([a, b, c].allSatisfy { $0.builtPage == nil })
    }

    @Test func pinNamesFolderIdentityAndDisclosureInvalidateParkedPages() {
        _ = NSApplication.shared
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        let tab = Tab(later: WKWebsiteDataStore.nonPersistent(), factory: .webKitOnly)
        let folder = Nest(name: "one")
        tab.nest = folder
        let pin = Tab(later: WKWebsiteDataStore.nonPersistent(), factory: .webKitOnly)
        pin.pin = "猫"
        let row = Parked(tabs: [pin, tab], active: nil)
        let pages = PhantomParkedPages()
        func sample(_ previous: PhantomParkedKey?) -> PhantomParkedKey {
            pages.key(row, travelling: [], space: .terminal, browser: browser, look: look, previous: previous)
        }
        let key = sample(nil)
        pin.pin = "🐈"
        #expect(sample(key) != key)
        pin.pin = "猫"
        folder.open = false
        #expect(sample(key) != key)
        folder.open = true
        #expect(sample(key) == key)
        tab.nest = Nest(id: folder.id, name: folder.name)
        #expect(sample(key) != key)
        #expect(tab.builtPage == nil && pin.builtPage == nil)
    }

    @Test func terminalPageTracksWorkspaceOrderEvenWithNoTabs() {
        guard TerminalSpace.on else { return }
        _ = NSApplication.shared
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        let pages = PhantomParkedPages()
        let row = Parked(tabs: [], active: nil)
        var a = Space(id: UUID(), name: "first", icon: TerminalSpace.icon, ownSignIns: false)
        var b = Space(id: UUID(), name: "second", icon: TerminalSpace.icon, ownSignIns: false)
        a.workspace = true
        b.workspace = true
        browser.spaces += [a, b]
        let key = pages.key(row, travelling: [], space: .terminal, browser: browser, look: look, previous: nil)
        let end = browser.spaces.count - 1
        browser.spaces.swapAt(end - 1, end)
        #expect(pages.key(row, travelling: [], space: .terminal, browser: browser, look: look, previous: key) != key)
    }
}
#endif
