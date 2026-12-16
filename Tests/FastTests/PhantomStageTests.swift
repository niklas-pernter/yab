#if PHANTOM_RUST
import Foundation
import Testing
@testable import Fast

@MainActor
struct PhantomStageTests {
    @Test func openingLifetimeIsPerTabAndNeverExtendsOnRead() {
        let openings = PhantomStage.Openings()
        let first = UUID(), second = UUID()
        openings.mark(first, now: 100)
        openings.mark(second, now: 100.5)
        let snapshot = openings.snapshot
        #expect(snapshot == [first: 100, second: 100.5])
        #expect(!openings.check(nil, now: 100.75, consume: true))
        #expect(openings.check(first, now: 100.75, consume: false))
        #expect(!openings.check(first, now: 101, consume: true))
        #expect(openings.check(second, now: 101, consume: true))
        #expect(!openings.check(second, now: 101, consume: true))
        #expect(openings.snapshot.isEmpty)
        openings.snapshot = snapshot
        #expect(openings.snapshot == snapshot)
    }

    @Test func wakingWithAFrameWaitsForPaintEvenWithoutAPreviousPage() {
        let still = PhantomStage.plan(opening: true, still: true, leaving: false, webKit: true, chromium: false)
        #expect(!still.opened && still.web && !still.remote)
        let opened = PhantomStage.plan(opening: true, still: false, leaving: true, webKit: true, chromium: false)
        #expect(opened.opened && !opened.web && !opened.remote)
        let remote = PhantomStage.plan(opening: false, still: true, leaving: false, webKit: false, chromium: true)
        #expect(!remote.opened && !remote.web && remote.remote)
    }

    @Test func scrollEventsDeferOneRefreshAndSkipAPreviousOwner() {
        var clock = PhantomStage.Clock()
        let first = clock.moved(now: 10, delay: 1)
        let next = clock.moved(now: 10.75, delay: 1)
        #expect(first == 1 && next == nil)
        let early = clock.fire(now: 11, ready: true)
        #expect(early.wait == 0.75 && !early.capture)
        let stale = clock.fire(now: 11.75, ready: false)
        #expect(stale.wait == 0 && !stale.capture)
        let pending = clock.moved(now: 12, delay: 0)
        #expect(pending == 0.05)
        let live = clock.fire(now: 12.25, ready: true)
        #expect(live.wait == 0 && live.capture)
        _ = clock.moved(now: 12.5, delay: 0.25)
        let limited = clock.fire(now: 12.75, ready: true)
        #expect(limited.wait == 1.5 && !limited.capture)
    }

    @Test func captureSizeIsStrictAtHalfAPoint() {
        func eligible(_ width: CGFloat, _ height: CGFloat) -> Bool {
            PhantomStage.allowsStill(held: false, previewing: false, device: false, away: false,
                                     delta: CGSize(width: width, height: height))
        }
        #expect(eligible(0.49, -0.49))
        #expect(!eligible(-0.5, 0))
        #expect(!eligible(0, 0.5))
    }
}
#endif
