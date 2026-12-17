#if PHANTOM_RUST
import PhantomTabs
import QuartzCore

/// Each native page request keeps its own ticket. A busy web process can
/// miss a reply or answer it after the user has moved to another video.
struct PhantomMediaPolls {
    enum Channel: UInt8 { case progress, words, chapters, subtitles }

    private var state = PhantomMediaState()

    mutating func tick(watched: Bool, held: Bool) -> Bool {
        phantom_media_tick(&state, watched, held)
    }

    mutating func captions(available: Bool, visible: Bool, enabled: Bool) -> Bool {
        phantom_media_captions(&state, available, visible, enabled)
    }

    mutating func captionDelay(playing: Bool, refresh: Bool = false, at now: Double = CACurrentMediaTime()) -> Double {
        phantom_caption_delay(&state, now, playing, refresh)
    }

    mutating func read(_ channel: Channel, settling: Double = 0, at now: Double = CACurrentMediaTime()) -> UInt64? {
        let ticket = phantom_media_read(&state, channel.rawValue, now, settling)
        return ticket == 0 ? nil : ticket
    }

    mutating func settle(_ channel: Channel, ticket: UInt64) -> Bool {
        phantom_media_settle(&state, channel.rawValue, ticket)
    }

    mutating func tracks(length: Double, empty: Bool, near: Bool,
                         at now: Double = CACurrentMediaTime()) -> PhantomMediaTracks {
        phantom_media_tracks(&state, now, length, empty, near)
    }

    mutating func reset(progressOnly: Bool = false) {
        phantom_media_reset(&state, progressOnly)
    }
}
#endif
