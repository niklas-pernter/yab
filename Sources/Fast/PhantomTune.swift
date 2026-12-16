#if PHANTOM_RUST
import Foundation
import PhantomTabs

/// Page reports carry only playback facts to Rust. Titles, artwork and
/// WebKit controls stay on the main actor with their tab.
@MainActor
enum PhantomTune {
    /// A metadata burst and opening the player can ask for the same full
    /// DOM walk in one turn. Defer only the read, never a user gesture.
    struct Reads {
        private var issued: UInt64 = 0
        private var queued = false
        private var applied: UInt64 = 0

        mutating func schedule() -> UInt64? {
            guard !queued else { return nil }
            issued &+= 1
            queued = true
            return issued
        }

        mutating func begin(_ ticket: UInt64) -> Bool {
            guard queued, ticket == issued else { return false }
            queued = false
            return true
        }

        mutating func accept(_ ticket: UInt64) -> Bool {
            guard ticket > applied else { return false }
            applied = ticket
            return true
        }

        mutating func invalidate() {
            queued = false
            applied = issued
        }
    }

    private static func clock(_ tune: Tune) -> PhantomTuneClock {
        PhantomTuneClock(duration: tune.duration, elapsed: tune.elapsed, stamp: tune.stamp,
                         behind: tune.behind, span: tune.span, playing: tune.playing, live: tune.live,
                         ad: tune.ad, quiet: tune.quiet, catching: tune.catching, loops: tune.loops,
                         next: tune.next, previous: tune.previous)
    }

    private static func apply(_ result: PhantomTuneUpdate, to tune: inout Tune) -> Bool {
        guard result.changed else { return false }
        let clock = result.clock
        tune.duration = clock.duration
        tune.elapsed = clock.elapsed
        tune.stamp = clock.stamp
        tune.behind = clock.behind
        tune.span = clock.span
        tune.live = clock.live
        tune.ad = clock.ad
        tune.quiet = clock.quiet
        tune.catching = clock.catching
        tune.loops = clock.loops
        tune.next = clock.next
        tune.previous = clock.previous
        return true
    }

    static func native(_ duration: Double, pageMedia: Bool, tune: inout Tune) -> Bool {
        let result = phantom_tune_native(clock(tune), duration, pageMedia)
        return apply(result, to: &tune)
    }

    static func page(_ found: [String: Any], now: Double, tune: inout Tune,
                     pageMedia: inout Bool) -> Bool {
        let reach = TuneWatch.reach(found["live"])
        let reading = PhantomTuneReading(
            elapsed: found["t"] as? Double ?? -1, duration: found["d"] as? Double ?? -1,
            edge: reach?.edge ?? 0, start: reach?.start ?? -1,
            live: reach != nil, ad: found["ad"] as? Bool ?? false,
            muted: found["muted"] as? Bool ?? false, waiting: found["wait"] as? Bool ?? false,
            loops: found["loop"] as? Bool ?? false, next: found["next"] as? Bool ?? false,
            previous: found["prev"] as? Bool ?? false)
        let result = phantom_tune_page(clock(tune), reading, now, LiveEdge.near)
        pageMedia = result.page_media
        return apply(result, to: &tune)
    }
}
#endif
