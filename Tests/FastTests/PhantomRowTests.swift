import AppKit
import Testing
import WebKit
@testable import Fast

@MainActor
struct PhantomRowTests {
    private func tabs(_ count: Int) -> [Tab] {
        _ = NSApplication.shared
        let store = WKWebsiteDataStore.nonPersistent()
        return (0..<count).map { i in
            let tab = Tab(later: store, factory: .webKitOnly)
            tab.restore(url: URL(string: "https://row.test/\(i)")!, title: String(i))
            return tab
        }
    }

    @Test func invalidMultiDragNeverReplacesAnotherTab() {
        let row = tabs(5)
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        browser.lay(row)
        var ids = row.map(\.id)
        ids[0] = ids[1]
        browser.arrange(loose: ids)
        #expect(browser.tabs.elementsEqual(row, by: { $0 === $1 }))
        browser.arrange(loose: row.reversed().map(\.id))
        #expect(browser.tabs.elementsEqual(row.reversed(), by: { $0 === $1 }))
    }

    @Test func bulkClosePreservesOriginalUndoPositionsAndFocus() {
        let row = tabs(10)
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        row.forEach { browser.prepare($0) }
        browser.lay(row)
        browser.activeID = row[2].id
        let batch = UUID()
        browser.close([row[2], row[4], row[5], row[7]], batch: batch)
        #expect(browser.activeID == row[8].id)
        #expect(browser.tabs.map(\.id) == [0, 1, 3, 6, 8, 9].map { row[$0].id })
        #expect(browser.ghosts.filter { $0.batch == batch }.map(\.index) == [2, 4, 5, 7])
    }

    #if PHANTOM_RUST
    private func forest(_ row: [Tab]) {
        let roots = (0..<12).map { Nest(name: "Root \($0)", open: !$0.isMultiple(of: 3)) }
        let children = (0..<72).map { i -> Nest in
            let child = Nest(name: "Child \(i)", open: !i.isMultiple(of: 4))
            child.parent = roots[i % roots.count]
            return child
        }
        for (i, tab) in row.enumerated() {
            tab.kept = true
            tab.nest = i.isMultiple(of: 11) ? roots[i % roots.count] : children[i % children.count]
        }
    }

    @Test func membershipAndOrderingMatchPinsTasksVisitorsAndSearchFolders() {
        let row = tabs(144)
        forest(row)
        let search = Nest(name: "Search", search: "Phantom")
        for i in stride(from: 1, to: row.count, by: 5) {
            row[i].kept = false
            row[i].nest = i.isMultiple(of: 2) ? search : nil
        }
        row[0].homeSpace = UUID()
        for i in [3, 7] {
            row[i].kept = false
            row[i].nest = nil
            row[i].pin = "Pin"
        }
        row[7].everywhere = UUID()
        let tasks = [Folders.Folder(id: "agent", members: [row[21].id, row[1].id, row[6].id], asking: []),
                     Folders.Folder(id: "hidden", members: [row[11].id, row[16].id], asking: [], sealed: true)]
        let tree = PhantomTree(row)
        #expect(tree.nests() == Folders.swiftNests(in: row))
        let arranged = tree.gather(tasks: tasks) ?? row
        let expected = Folders.swiftGather(row, tasks: tasks) ?? row
        #expect(arranged.elementsEqual(expected, by: { $0 === $1 }))
        #expect(arranged.count == row.count)
        #expect(PhantomTree(arranged).gather(tasks: tasks) == nil)
        #expect(row.allSatisfy { $0.builtPage == nil })
    }

    @Test func nestedDisclosureMatchesEveryPlaceAndHeader() {
        let row = tabs(241)
        forest(row)
        var made = Folders.nests(in: row)
        let root = made[0]
        made[0] = Folders.Folder(id: root.id, members: root.members, asking: [row[12].id], nest: root.nest)
        let folding: Set<String> = [root.id, made[2].id]
        let awake = Set(row.prefix(32).map(\.id))
        let suppressed: Set<UUID> = [row[0].id, row[12].id]
        let open: (Folders.Folder) -> Bool = { $0.nest?.open == true }
        for folders in [made, Array(made.dropFirst())] {
            for held in [nil, root.id, made[2].id] {
                var expected: [UUID: Folders.Place] = [:]
                let hidden = Folders.swiftLayout(folders, isOpen: open, folding: folding, carried: held,
                                                 active: row[0].id, partner: row[72].id, unpeeked: suppressed,
                                                 awake: awake, into: &expected)
                let result = Folders.lay(folders, isOpen: open, whole: [], folding: folding, carried: held,
                                         active: row[0].id, unpeeked: suppressed, awake: awake, partner: { _ in row[72].id })
                #expect(result.tucked == hidden)
                #expect(result.places == expected)
            }
        }
        #expect(row.allSatisfy { $0.builtPage == nil })
    }

    @Test func crossedSplitsAndDragMatchSequentialRepair() {
        let row = tabs(96)
        let pairs = (0..<42).map { i in Pair(first: row[95 - i].id, second: row[i].id, share: 0.32) }
        let missing = Pair(first: UUID(), second: row[22].id)
        let overlap = Pair(first: row[21].id, second: row[47].id)
        for links in [pairs, pairs + [missing], pairs + [overlap]] {
            let before = Browser.swiftRepair(row, links)
            let after = PhantomRows.repair(row, links)
            #expect(before.kept == after.kept)
            #expect(before.row?.map(\.id) == after.row?.map(\.id))
        }
        for to in [-1, 0, 4, 64, 301] {
            for partner in [nil, row[1].id, row[94].id, UUID()] {
                let wanted = Browser.swiftMoving(row, row[35].id, to: to, with: partner)
                let got = Browser.moving(row, row[35].id, to: to, with: partner)
                #expect(wanted.elementsEqual(got, by: { $0 === $1 }))
            }
        }
        #expect(row.allSatisfy { $0.builtPage == nil })
    }

    @Test func pairLookupIsInvalidatedOnWorkspaceChange() {
        let row = tabs(48)
        let browser = Browser(windowID: UUID())
        defer { browser.letGo(); browser.stopWatching() }
        browser.lay(row)
        browser.pairs = stride(from: 0, to: 40, by: 2).map { Pair(first: row[$0].id, second: row[$0 + 1].id) }
        #expect(browser.partner(of: row[0]) === row[1])
        browser.pairs = Array(browser.pairs.dropFirst())
        #expect(browser.partner(of: row[0]) == nil)
        #expect(browser.partner(of: row[2]) === row[3])
    }

    @Test func workspaceTransfersPreserveIdentityAndOnlyCompleteParkedPairs() {
        var row = tabs(7)
        row[4] = Tab(shy: true, later: .nonPersistent(), factory: .webKitOnly)
        for tab in row.prefix(6) { tab.restore(url: TerminalPage.url, title: "Terminal") }
        let pairs = stride(from: 0, to: 6, by: 2).map { Pair(first: row[$0].id, second: row[$0 + 1].id) }
        for parked in [true, false] {
            let plan = PhantomTerminals.transfer(row, pairs: pairs, active: row[1].id, parked: parked,
                                                 travels: { $0 === row[3] || $0 === row[5] })
            #expect(plan.moving.elementsEqual(row.prefix(3), by: { $0 === $1 }))
            #expect(plan.staying.elementsEqual(row.dropFirst(3), by: { $0 === $1 }))
            #expect(plan.kept == [pairs[2]])
            #expect(plan.split == (parked ? [pairs[0]] : []))
            #expect(plan.focus)
        }
        #expect(row.allSatisfy { $0.terminalSession == nil && $0.builtPage == nil })
    }

    @Test func sessionEventsRetainPriorityAndDoNotRepeatAcknowledgedAlerts() {
        typealias State = PhantomTerminals.State
        let poses: [FacePose?] = [nil, .hand, .think, .stuck, .done]
        for a in poses {
            for b in poses {
                let states = [a, b]
                let lead = states.indices.filter { states[$0] != nil }
                    .min { TerminalSpace.rank(states[$0]) < TerminalSpace.rank(states[$1]) }
                #expect(PhantomTerminals.lead(states.map { State(pose: $0).rawValue }) == lead)
            }
        }
        for previous: pid_t in [0, 42, 43] {
            for current: pid_t in [0, 42, 43] {
                let plan = PhantomTerminals.foreground(previous: previous, shell: 11, group: current)
                #expect(plan.directory == TerminalSession.needsFolder(previous: previous, current: current))
                #expect(plan.command == (previous != current))
            }
        }
        let unseen = PhantomTerminals.indicator(previous: .working, current: .done, active: false, running: false, unseen: false)
        #expect(unseen.unseen)
        #expect(PhantomTerminals.pose(.done, running: false, unseen: true) == .done)
        #expect(PhantomTerminals.pose(.error, running: false, unseen: false) == nil)
        #expect(PhantomTerminals.pose(.blocked, running: true, unseen: false) == .hand)
        #expect(PhantomTerminals.pose(.working, running: false, unseen: false) == nil)
    }

    @Test func compareWorkspacePoliciesWhenRequested() {
        guard ProcessInfo.processInfo.environment["YAB_TAB_BENCH"] == "1" else { return }
        let row = tabs(512)
        forest(row)
        let folders = Folders.swiftNests(in: row)
        let pairs = (0..<192).map { i in Pair(first: row[511 - i].id, second: row[i].id, share: 0.38) }
        let open: (Folders.Folder) -> Bool = { $0.nest?.open == true }
        let key = row[77].id

        func measure(_ name: String, _ swift: () -> Int, _ rust: () -> Int) {
            func time(_ operation: () -> Int) -> (Double, Int) {
                let start = DispatchTime.now().uptimeNanoseconds
                let result = operation()
                return (Double(DispatchTime.now().uptimeNanoseconds - start) / 1e6, result)
            }
            var before: [Double] = [], after: [Double] = []
            for round in 0...9 {
                let odd = round % 2 == 1
                let a = time(odd ? swift : rust)
                let b = time(odd ? rust : swift)
                #expect(a.1 == b.1)
                guard round > 0 else { continue }
                before.append(odd ? a.0 : b.0)
                after.append(odd ? b.0 : a.0)
            }
            print("TAB_BENCH \(name) 512 tabs ms/call swift=\(before.sorted()[4]) rust=\(after.sorted()[4]) samples=\(before) \(after)")
        }
        measure("membership-order", {
            let groups = Folders.swiftNests(in: row)
            let ordered = Folders.swiftGather(row, tasks: []) ?? row
            return groups.count ^ ordered[118].id.hashValue
        }, {
            let tree = PhantomTree(row)
            let groups = tree.nests()
            let ordered = tree.gather(tasks: []) ?? row
            return groups.count ^ ordered[118].id.hashValue
        })
        measure("nested-layout", {
            var places: [UUID: Folders.Place] = [:]
            let count = Folders.swiftLayout(folders, isOpen: open, folding: [], carried: nil, active: key, partner: nil,
                                            unpeeked: [], awake: [], into: &places)
            return count + places.count + (places[key]?.depth ?? 0)
        }, {
            let result = Folders.lay(folders, isOpen: open, whole: [], folding: [], active: key)
            return result.tucked + result.places.count + (result.places[key]?.depth ?? 0)
        })
        measure("split-repair", {
            let result = Browser.swiftRepair(row, pairs)
            return result.kept.count ^ (result.row?[81].id.hashValue ?? 0)
        }, {
            let result = PhantomRows.repair(row, pairs)
            return result.kept.count ^ (result.row?[81].id.hashValue ?? 0)
        })
        #expect(row.allSatisfy { $0.builtPage == nil })
    }
    #endif
}
