#if PHANTOM_RUST
import Foundation
import Testing
@testable import Fast

@MainActor
struct PhantomTuneTests {
    @Test func endingASessionCancelsPauseSeekAndReads() throws {
        var pending = TuneWatch.Pending()
        let generation = pending.generation
        let asked = pending.asked
        let pause = DispatchWorkItem {}
        pending.settling = pause
        let ticket = pending.reads.schedule()
        let previous = try #require(ticket)
        let started = pending.beginRead(previous)
        #expect(started)
        pending.seeking = true
        pending.nextSeek = (0.7, false)

        pending.invalidate()
        #expect(pending.generation != generation && pending.asked != asked)
        #expect(pause.isCancelled && pending.settling == nil)
        #expect(!pending.seeking && pending.nextSeek == nil)
        let late = pending.reads.accept(previous)
        let fresh = pending.reads.schedule()
        #expect(!late && fresh != nil)
    }

    @Test func committingASeekDiscardsOldClocksAndWaitsForTheFinalSeek() throws {
        var pending = TuneWatch.Pending()
        let generation = pending.generation
        let ticket = pending.reads.schedule()
        let previous = try #require(ticket)
        let started = pending.beginRead(previous)
        #expect(started)
        let queued = pending.reads.schedule()
        let waiting = try #require(queued)
        pending.seeking = true
        pending.nextSeek = (0.2, true)

        pending.commit()
        let late = pending.reads.accept(previous)
        let cancelled = pending.beginRead(waiting)
        #expect(!late && !cancelled)
        #expect(pending.generation == generation && pending.seeking && pending.nextSeek == nil)

        let duringUpdate = pending.reads.schedule()
        let deferred = try #require(duringUpdate)
        pending.nextSeek = (0.8, false)
        let premature = pending.beginRead(deferred)
        #expect(!premature)
        pending.nextSeek = nil
        pending.seeking = false
        let fresh = pending.reads.schedule()
        let current = try #require(fresh)
        let began = pending.beginRead(current)
        let applied = pending.reads.accept(current)
        #expect(began && applied)
    }

    @Test func multipleReadsShareOneWalkAndLateReportsExpire() throws {
        var reads = PhantomTune.Reads()
        func schedule() throws -> UInt64 {
            let ticket = reads.schedule()
            return try #require(ticket)
        }
        let first = try schedule()
        let duplicate = reads.schedule()
        let started = reads.begin(first)
        #expect(duplicate == nil && started)
        let second = try schedule()
        let active = reads.begin(second)
        let current = reads.accept(second)
        let stale = reads.accept(first)
        #expect(active && current && !stale)
        let previous = try schedule()
        reads.invalidate()
        let replacement = try schedule()
        let cancelled = reads.begin(previous)
        let late = reads.accept(previous)
        let next = reads.begin(replacement)
        let applied = reads.accept(replacement)
        #expect(!cancelled && !late && next && applied)
    }

    @Test func repeatedPausedReportStillTellsWebKitAnElementExists() {
        var tune = Tune(title: "Clip", duration: 60, elapsed: 30, stamp: 1)
        var hasMedia = false
        let report: [String: Any] = ["t": 30.0, "d": 60.0]
        let changed = PhantomTune.page(report, now: 2, tune: &tune, pageMedia: &hasMedia)
        #expect(!changed && hasMedia && tune.stamp == 1)
        let native = PhantomTune.native(.infinity, pageMedia: hasMedia, tune: &tune)
        #expect(!native && !tune.live)
        let missing = PhantomTune.page([:], now: 3, tune: &tune, pageMedia: &hasMedia)
        #expect(!missing && !hasMedia)
        let radio = PhantomTune.native(.infinity, pageMedia: hasMedia, tune: &tune)
        #expect(radio && tune.live && tune.duration == 0)
    }

    @Test func broadcastAdAndRecordingKeepTheRightClock() {
        var tune = Tune(title: "Music", artist: "Station", playing: true)
        var hasMedia = false
        let report: [String: Any] = ["t": 300.0, "live": [100.0, 310.0], "prev": true]
        let started = PhantomTune.page(report, now: 10, tune: &tune, pageMedia: &hasMedia)
        #expect(started && tune.live && tune.behind == 10 && tune.span == 210 && tune.previous)
        let ad: [String: Any] = ["t": 4.0, "d": 10.0, "ad": true, "muted": true]
        let interrupted = PhantomTune.page(ad, now: 20, tune: &tune, pageMedia: &hasMedia)
        #expect(interrupted && tune.ad && tune.quiet && tune.elapsed == 300 && tune.stamp == 10)
        let repeated = PhantomTune.page(ad, now: 21, tune: &tune, pageMedia: &hasMedia)
        #expect(!repeated && tune.live)
        let video: [String: Any] = ["t": 9.9, "d": 10.0, "loop": true, "next": true]
        let ended = PhantomTune.page(video, now: 30, tune: &tune, pageMedia: &hasMedia)
        #expect(ended && !tune.live && !tune.ad && !tune.loops && tune.duration == 10)
        #expect(tune.next && !tune.previous && tune.title == "Music" && tune.artist == "Station")
    }
}
#endif
