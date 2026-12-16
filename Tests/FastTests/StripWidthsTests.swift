import CoreGraphics
import Foundation
import Testing
@testable import Fast

struct StripWidthsTests {
    private func solve(_ room: CGFloat, outer: Int = 3, inner: Int = 2,
                       active: Bool = false) -> StripWidths {
        StripWidths.solve(room: room, outer: outer, inner: inner, fixed: 50,
                          activeInside: active)
    }

    @Test func givesFolderRoomFirst() {
        let full = solve(50 + 5 * 186)
        #expect(full.inner == 186 && full.outer == 186)
        let first = solve(50 + 3 * 186 + 2 * 100)
        #expect(first.inner == 100 && first.outer == 186)
        let second = solve(50 + 3 * 120 + 2 * 80)
        #expect(second.inner == 80 && second.outer == 120)
    }

    @Test func givesUpTitlesInOrder() {
        let inner = solve(50 + 3 * 80 + 2 * 50)
        #expect(inner.inner == 50 && inner.outer == 80)
        let outer = solve(50 + 3 * 50 + 2 * 36)
        #expect(outer.inner == 36 && outer.outer == 50)
        let scrolling = solve(1)
        #expect(scrolling.inner == 36 && scrolling.outer == 36)
        #expect(scrolling.content > 1)
    }

    @Test func activeInsideKeepsTitle() {
        let widths = solve(50 + 3 * 36 + 80 + 36, active: true)
        #expect(widths.activeInner == 80)
        #expect(widths.inner == 36)
        #expect(widths.outer == 36)
    }

    @Test func activeOutsideKeepsTitle() {
        let widths = StripWidths.solve(room: 50 + 80 + 2 * 36 + 2 * 36,
                                       outer: 3, inner: 2, fixed: 50, activeOutside: true)
        #expect(widths.activeOuter == 80)
        #expect(widths.outer == 36)
        #expect(widths.inner == 36)
    }

    @Test func openingOnlyChangesFolderWhenThereIsRoom() {
        let shut = StripWidths.solve(room: 800, outer: 3, inner: 0, fixed: 50)
        let open = StripWidths.solve(room: 800, outer: 2, inner: 2, fixed: 80)
        #expect(shut.outer == 186 && open.outer == 186)
        #expect(open.inner < 186)
        #expect(open.content <= 800)
    }

    @Test func severalFoldersShareInnerWidth() {
        let widths = solve(50 + 3 * 186 + 4 * 100, inner: 4)
        #expect(widths.inner == 100)
        #expect(widths.outer == 186)
    }

    @MainActor @Test func arrivingStripKeepsNestedFolderHeadsAndTheKeptDivider() {
        let parent = Nest(name: "Project", open: true)
        let child = Nest(name: "Research", open: false)
        child.parent = parent
        let first = Tab(), second = Tab(), loose = Tab(), today = Tab()
        for tab in [first, second] { tab.kept = true; tab.nest = child }
        loose.kept = true
        loose.nest = parent
        let items = StripItem.items([first, second, loose, today], active: today.id)
        #expect(items.map(\.id) == [parent.key, child.key, loose.id.uuidString, "stroke", today.id.uuidString])
    }

#if PHANTOM_RUST
    @MainActor @Test func plannedGroupReusesOneHeadAndSkipsPinsAheadOfTheRun() throws {
        let folders = Folders(emptiesFile: nil)
        let ahead = Tab(), held = Tab(), companion = Tab(), today = Tab()
        ahead.pin = "shared"
        let target = UUID()
        let widths = StripWidths(outer: 90, inner: 40, activeInner: 80, activeOuter: 100, content: 0)
        let row = try #require(PhantomStrip.layout([ahead, held, companion, today], folders: folders,
                                                 each: 90, widths: widths, active: held.id, away: [ahead.id],
                                                 held: held.id, group: [held.id, companion.id], pin: false,
                                                 kept: true, out: false, nest: target))
        let gap = Metrics.tabGap
        #expect(row.tabs[ahead.id] == nil)
        #expect(row.folders[Nest.key(target)] == 0)
        #expect(row.tabs[held.id] == 90 + gap)
        #expect(row.tabs[companion.id] == 170 + 2 * gap)
        #expect(row.folders[Folders.line] == 210 + 3 * gap)
        #expect(row.tabs[today.id] == 210 + KeptDivider.width + 4 * gap)
    }

    @MainActor @Test func aSplitSharesOneDragSlotAndAFolderOwnsItsHead() {
        let first = Tab(), second = Tab(), last = Tab()
        let slots = ([first.id: 1, second.id: 1, last.id: 3], ["folder": 3])
        let places: PhantomStrip.Positions = ([first.id: 10, second.id: 34, last.id: 120], ["folder": 90])
        let points = PhantomStrip.points([first, second, last], folders: Folders(emptiesFile: nil),
                                         slots: slots, places: places)
        #expect(points.map(\.value) == [10, 90])
        #expect(PhantomStrip.slot(points, leading: 50, each: 40) == 2)
    }
#endif
}
