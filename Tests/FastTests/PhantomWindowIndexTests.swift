import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor @Suite(.serialized)
struct PhantomWindowIndexTests {
    @Test func terminalOwnershipFollowsTheCurrentRowAcrossWindows() throws {
        try #require(Store.testing && Store.unitTests)
        _ = NSApplication.shared
        let windows = BrowserWindows.shared
        let store = WKWebsiteDataStore.nonPersistent()
        let measure = ProcessInfo.processInfo.environment["YAB_REPORT_BENCH"] == "1"
        let count = measure ? 256 : 48
        var made = [(Browser, NSWindow)]()
        defer {
            for (browser, window) in made {
                windows.forgetForTests(browser)
                window.close()
                browser.tabs.forEach { $0.close() }
                browser.letGo()
                browser.stopWatching()
            }
        }
        for _ in 0..<2 {
            let browser = Browser(windowID: UUID())
            let window = NSWindow(contentRect: NSRect(x: -20_000, y: -20_000, width: 600, height: 400),
                                  styleMask: .borderless, backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            made.append((browser, window))
            windows.register(window, for: browser)
            browser.lay((0..<count).map { _ in Tab(later: store, factory: .webKitOnly) })
        }
        let (a, first) = made[0], (b, second) = made[1]
        let terminal = try #require(b.tabs.last)
        terminal.restore(url: TerminalPage.url, title: "Terminal")
        let missing = UUID()
        for _ in 0..<6 {
            #expect(windows.owner(of: terminal.id)?.window === second)
            #expect(windows.owner(of: missing) == nil)
        }
        if measure {
            let queries = [missing, terminal.id, a.tabs[count-1].id, b.tabs[30].id]
            let reference = windows.browsers
            func sample(_ lookup: (UUID) -> Browser?) -> (Int, Double) {
                var found = 0
                let start = DispatchTime.now().uptimeNanoseconds
                for i in 0..<8_192 {
                    if lookup(queries[i % queries.count]) != nil { found += 1 }
                }
                return (found, Double(DispatchTime.now().uptimeNanoseconds - start) / 1e6)
            }
            var before = [Double](), after = [Double]()
            for i in 0...5 {
                let scan: (UUID) -> Browser? = { id in reference.first { $0.tabs.contains { $0.id == id } } }
                let indexed: (UUID) -> Browser? = { windows.owner(of: $0)?.browser }
                let oldFirst = i.isMultiple(of: 2)
                let left = sample(oldFirst ? scan : indexed)
                let right = sample(oldFirst ? indexed : scan)
                #expect(left.0 == 6_144 && left.0 == right.0)
                if i == 0 { continue }
                before.append(oldFirst ? left.1 : right.1)
                after.append(oldFirst ? right.1 : left.1)
            }
            print("REPORT_BENCH 8192 ownership queries across 512 tabs ms before \(before) after \(after)")
        }
        b.lay(Array(b.tabs.dropLast()))
        #expect(windows.owner(of: terminal.id) == nil)
        a.lay([terminal] + a.tabs)
        #expect(windows.owner(of: terminal.id)?.window === first)
        a.lay(Array(a.tabs.reversed()))
        #expect(windows.owner(of: terminal.id)?.browser === a)
        a.lay(Array(a.tabs.dropLast()))
        let replacement = Tab(id: terminal.id, later: store, factory: .webKitOnly)
        b.lay(b.tabs + [replacement])
        #expect(windows.owner(of: terminal.id)?.window === second)
        #expect(b.tab(id: terminal.id) === replacement)
        windows.forgetForTests(b)
        #expect(windows.owner(of: terminal.id) == nil)
        terminal.close()
    }
}
