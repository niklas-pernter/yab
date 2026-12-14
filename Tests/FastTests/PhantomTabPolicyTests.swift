#if PHANTOM_RUST
import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor
struct PhantomTabPolicyTests {
    private func tabs(_ count: Int) -> [Tab] {
        _ = NSApplication.shared
        let store = WKWebsiteDataStore.nonPersistent()
        return (0..<count).map { i in
            let tab = Tab(later: store, factory: .webKitOnly)
            tab.touch(at: Date(timeIntervalSinceReferenceDate: Double(i * 73 % 89)))
            return tab
        }
    }

    private func pairs(_ row: [Tab]) -> [Pair] {
        stride(from: 0, to: row.count - 1, by: 8).map {
            Pair(first: row[$0].id, second: row[$0 + 1].id)
        }
    }

    private func previews(_ count: Int) -> [PageStills.Entry] {
        (0..<count).map { i in
            PageStills.Entry(owner: UUID(), used: Double(i * 3 % 17), bytes: (i % 6 + 1) << 20,
                             reduced: i % 5 == 1, near: i % 7 == 2, showing: i % 11 == 3)
        }
    }

    @Test func lookupFollowsTheRowAndNeverRetainsAReplacedTab() throws {
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        var row = tabs(128)
        browser.lay(row)
        let id = row[78].id
        for _ in 0..<12 { #expect(browser.tab(id: id) === row[78]) }
        row.reverse()
        browser.lay(row)
        for tab in row { #expect(browser.tab(id: tab.id) === tab) }
        let index = try #require(row.firstIndex { $0.id == id })
        row[index] = Tab(id: id, later: .nonPersistent(), factory: .webKitOnly)
        browser.lay(row)
        for _ in 0..<12 { #expect(browser.tab(id: id) === row[index]) }
        row.remove(at: index)
        browser.lay(row)
        for _ in 0..<12 { #expect(browser.tab(id: id) == nil) }
        #expect(browser.tab(id: nil) == nil)
        browser.lay([])
        #expect(browser.tab(id: row[0].id) == nil)
    }

    @Test func switchAndCloseMatchSwiftIncludingSleepingPinsAndOwnedTabs() {
        var row = tabs(128)
        row.append(Tab(shy: true, bench: true, factory: .webKitOnly))
        for i in stride(from: 0, to: row.count, by: 5) {
            row[i].restore(url: URL(string: "https://example.test/\(i)")!, title: "Tab \(i)")
            if i % 3 == 0 { row[i].pin = "P" }
        }
        for active in [nil, row[1].id, row.last?.id] {
            for split in [[], pairs(row)] {
                for limit in [nil, 0, 1, 5, 150] {
                    let result = PhantomTabPolicy.order(row, active: active, pairs: split, limit: limit)
                    let expected = Switcher.swiftOrder(row, active: active, pairs: split, limit: limit)
                    #expect(result.map(\.id) == expected.map(\.id))
                }
            }
        }
        for live in [false, true] {
            let expected = row.filter { !Switcher.agents($0) && (!$0.asleep || (!live && $0.pin == nil && !$0.kept)) }
                .max { $0.touched < $1.touched }
            #expect(PhantomTabPolicy.back(row, liveOnly: live) === expected)
        }
    }

    @Test func previewDecisionsMatchSwift() {
        for count in [0, 1, 3, 15, 128] {
            let frames = previews(count)
            for budget in [0, 1 << 20, 48 << 20, 256 << 20] {
                for whole in [0, 3, 16] {
                    let expected = PageStills.swiftPlan(frames, budget: budget, whole: whole)
                    let plan = PageStills.plan(frames, budget: budget, whole: whole)
                    #expect(plan.reduce == expected.reduce)
                    #expect(plan.drop == expected.drop)
                }
            }
        }
    }

    @Test func liveProtectionsOutrankEveryMemoryEstimate() {
        let row = tabs(9)
        let blocked = ["playing sound", "on a call", "downloading", "on screen",
                       "holding something typed or picked", "pinned", "kept", "answering"]
        let reasons = Dictionary(uniqueKeysWithValues: zip(row.map(\.id), blocked))
        let chosen = PhantomTabPolicy.relief(row, recent: [row[8].id], now: 100,
                                           reason: { reasons[$0.id] }, weight: { _ in .max })
        #expect(chosen === row[8])
        let none = PhantomTabPolicy.relief(Array(row.dropLast()), recent: [], now: 100,
                                          reason: { reasons[$0.id] }, weight: { _ in .max })
        #expect(none == nil)
    }

    /// Alternating samples include Swift record packing, the FFI call and
    /// mapping results back to objects. No timing threshold in CI.
    @Test func compareTabPoliciesWhenRequested() {
        guard ProcessInfo.processInfo.environment["YAB_TAB_BENCH"] == "1" else { return }
        let row = tabs(256), frames = previews(64)
        let splits = pairs(row)
        let active = row[120].id
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        browser.lay(row)

        func measure(_ name: String, times: Int, swift: (Int) -> Int, rust: (Int) -> Int) {
            func sample(_ f: (Int) -> Int) -> (Double, Int) {
                var sum = 0
                let start = DispatchTime.now().uptimeNanoseconds
                for i in 0..<times { sum &+= f(i) }
                let elapsed = DispatchTime.now().uptimeNanoseconds - start
                return (Double(elapsed) / Double(times), sum)
            }
            var before: [Double] = [], after: [Double] = []
            for round in 0...9 {
                let first = sample(round.isMultiple(of: 2) ? swift : rust)
                let second = sample(round.isMultiple(of: 2) ? rust : swift)
                #expect(first.1 == second.1)
                if round == 0 { continue }
                before.append(round.isMultiple(of: 2) ? first.0 : second.0)
                after.append(round.isMultiple(of: 2) ? second.0 : first.0)
            }
            print("TAB_BENCH \(name) ns/call swift=\(before.sorted()[4]) rust=\(after.sorted()[4]) samples=\(before) \(after)")
        }
        for split in [[], splits] {
            let label = split.isEmpty ? "single" : "split"
            measure("switch-\(label)", times: 100, swift: { i in
                Switcher.swiftOrder(row, active: active, pairs: split, limit: nil)[i].id.hashValue
            }, rust: { i in
                PhantomTabPolicy.order(row, active: active, pairs: split, limit: nil)[i].id.hashValue
            })
        }
        measure("previews", times: 500, swift: { i in
            PageStills.swiftPlan(frames, budget: (48 + i % 4) << 20, whole: 3).drop.count
        }, rust: { i in
            PageStills.plan(frames, budget: (48 + i % 4) << 20, whole: 3).drop.count
        })
        let ids = (0..<256).map { row[$0 * 73 % 256].id }
        measure("lookup", times: 8192, swift: { i in
            let id = ids[i % ids.count]
            return browser.tabs.first { $0.id == id }?.id.hashValue ?? 0
        }, rust: { i in
            browser.tab(id: ids[i % ids.count])?.id.hashValue ?? 0
        })
    }
}
#endif
