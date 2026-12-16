#if PHANTOM_RUST
import AppKit
import Testing
@testable import Fast

@MainActor
struct PhantomPageUpdatesTests {
    @Test func latestURLAndColorConfirmationHaveIndependentDeadlines() {
        var clock = PhantomPageUpdates()
        let first = clock.update(.webKit, at: 2)
        let next = clock.update(.webKit, at: 2.1)
        #expect(next.deadline > first.deadline)
        let check = clock.update(.confirm, at: 2.2)
        #expect(check.deadline < next.deadline)
        let superseded = clock.update(.supersede, at: 2.25)
        #expect(superseded.deadline == next.deadline)
        let early = clock.update(.wake, at: first.deadline)
        #expect(!early.arrival && !early.confirm && !early.scroll)
        let due = clock.update(.wake, at: next.deadline)
        #expect(due.arrival && !due.confirm && !due.scroll)
        let late = clock.update(.wake, at: 6)
        #expect(late.arrival && late.deadline.isInfinite)
    }

    @Test func scrollingChangesOnlyLightnessAndCanShareAnArrival() {
        var clock = PhantomPageUpdates()
        let scroll = clock.update(.scroll, at: 10)
        let burst = clock.update(.scroll, at: 10.08)
        #expect(scroll.deadline == burst.deadline)
        let read = clock.update(.wake, at: scroll.deadline)
        #expect(read.scroll && !read.confirm && !read.arrival)
        _ = clock.update(.webKit, at: 13)
        _ = clock.update(.scroll, at: 13.25)
        let joined = clock.update(.wake, at: 13.41)
        #expect(joined.arrival && joined.scroll && !joined.confirm)
    }

    @Test func sampledColorsKeepTheFirstMajorityAndRejectMalformedStrips() throws {
        let pixels: [UInt8] = (0..<48).flatMap { i -> [UInt8] in
            let value: UInt8 = i < 12 ? 30 : i < 36 ? 40 : 80
            return [value, value, value, 255]
        }
        let color = try #require(PhantomPageUpdates.tone(pixels, width: 48, height: 1))
        let expected = (12.0 * 30.0 + 24.0 * 40.0) / 36.0 / 255.0
        #expect(abs(color.redComponent - expected) < 0.00001)
        #expect(PhantomPageUpdates.tone(pixels, width: 48, height: 2) == nil)
        #expect(PhantomPageUpdates.lightness([255, 255, 255, 255, 0, 0, 0, 0]) == 1)
        #expect(PhantomPageUpdates.lightness([64, 64, 64, 64]) == nil)
    }
}
#endif
