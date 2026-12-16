#if PHANTOM_RUST
import Foundation
import PhantomTabs
import Testing
@testable import Fast

struct PhantomPagingTests {
    @Test func reversingASwipeRetainsOneTerminalHeaderUntilItLeavesTheGroup() {
        let forward = phantom_paging_follow(-240, 240, true, true)
        #expect(forward.build && forward.offset == -120 && forward.opacity == 0.5)
        let toward = SpacePager.headerRoute(count: 5, home: 2, from: 2, toward: 2 + forward.toward, terminal: 2, mail: 1)
        #expect(toward.word && !toward.doors)
        let reverse = phantom_paging_follow(72, 240, true, true)
        let away = SpacePager.headerRoute(count: 5, home: 2, from: 2, toward: 2 + reverse.toward, terminal: 2, mail: 1)
        #expect(!away.word && away.doors)
        let edge = phantom_paging_follow(-240, 240, true, false)
        #expect(!edge.build && edge.offset < 0)
        #expect(SpacePaging.landing(offset: edge.offset, speed: -800, page: 240, back: true, forward: false) == 0)
    }

    @Test func velocityAndOpacityKeepTheSameAnchorAndRespectTheQuarterPointCutoff() {
        let moving = phantom_paging_release(-160, -80, 200, true, true)
        #expect(moving.step == 1 && moving.target == -200)
        #expect(moving.velocity == -40 && moving.pace == 1)
        #expect(phantom_paging_release(-199.75, -80, 200, true, true).pace == 0)
        #expect(SpacePaging.speed([(0, 900), (1, 8), (1, -3)], liftedAt: 1) == -360)
        #expect(SpacePaging.speed([(1, 3)], liftedAt: 1.05) == 0)
    }

    @Test func theWorkspaceDragRangeExcludesTheLiftedMarkAtBothDensities() {
        for pitch in [10.0, 23.0] {
            let back = phantom_workspace_drag(6, 4, -1.5 * pitch, pitch)
            #expect(back.slot == 2 && back.first == 2 && back.end == 4 && back.shift == pitch)
            let forward = phantom_workspace_drag(6, 2, 100 * pitch, pitch)
            #expect(forward.slot == 5 && forward.first == 3 && forward.end == 6 && forward.shift == -pitch)
        }
    }

    @Test func wheelStateIsLocalAndCopiesIndependently() {
        var a = SpaceWheel()
        let start = a.take(.init(dx: 0, dy: -1, precise: false, shift: true, time: 1))
        #expect(start == 0)
        var b = a
        b.reset()
        let next = SpaceWheel.Move(dx: -1, dy: 0, precise: false, time: 1.04)
        let continued = a.take(next), reset = b.take(next)
        #expect(continued == 1 && reset == 0)
    }
}
#endif
