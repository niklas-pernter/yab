//! One floating video's progress, caption and track reads. Native callbacks
//! may arrive after a timeout, a seek, a source change or a new window.
const PROGRESS: u8 = 0;
const WORDS: u8 = 1;
const CHAPTERS: u8 = 2;
const SUBTITLES: u8 = 3;
const TIMEOUT: f64 = 2.0;

#[repr(C)]
#[derive(Default)]
pub struct State {
    serial: u64,
    progress: u64,
    words: u64,
    chapters: u64,
    subtitles: u64,
    progress_at: f64,
    words_at: f64,
    chapter_at: f64,
    choice_at: f64,
    length: f64,
    tries: u8,
    odd: bool,
    choosing: bool,
}

#[repr(C)]
#[derive(Default)]
pub struct Tracks {
    chapters: u64,
    subtitles: u64,
    fresh: bool,
}

impl State {
    fn issue(&mut self) -> u64 {
        self.serial = self.serial.wrapping_add(1).max(1);
        self.serial
    }

    fn read(&mut self, channel: u8, now: f64, settling: f64) -> u64 {
        match channel {
            PROGRESS => {
                if now <= settling || (self.progress != 0 && now - self.progress_at <= TIMEOUT) {
                    return 0;
                }
                self.progress_at = now;
                self.progress = self.issue();
                self.progress
            }
            WORDS => {
                if self.words != 0 && now - self.words_at <= TIMEOUT {
                    return 0;
                }
                self.words_at = now;
                self.words = self.issue();
                self.words
            }
            SUBTITLES => {
                // A direct choice always supersedes a background track read.
                self.choosing = true;
                self.choice_at = now;
                self.subtitles = self.issue();
                self.subtitles
            }
            _ => 0,
        }
    }

    fn settle(&mut self, channel: u8, ticket: u64) -> bool {
        let slot = match channel {
            PROGRESS => &mut self.progress,
            WORDS => &mut self.words,
            CHAPTERS => &mut self.chapters,
            SUBTITLES => &mut self.subtitles,
            _ => return false,
        };
        if ticket == 0 || *slot != ticket {
            return false;
        }
        *slot = 0;
        if channel == SUBTITLES {
            self.choosing = false;
        }
        true
    }

    // YouTube can publish chapters seconds after playback starts. Try
    // four times while empty, then refresh only when controls are visible.
    fn tracks(&mut self, now: f64, length: f64, empty: bool, near: bool) -> Tracks {
        let fresh = self.tries == 0 || (self.length - length).abs() >= 1.0;
        let elapsed = now - self.chapter_at;
        if fresh {
            self.tries = 1;
            self.choosing = false;
            self.words = 0;
        } else if empty && self.tries < 4 {
            if elapsed <= 3.0 {
                return Tracks::default();
            }
            self.tries += 1;
        } else if !near || elapsed <= 15.0 {
            return Tracks::default();
        }
        self.length = length;
        self.chapter_at = now;
        self.chapters = if length > 0.0 { self.issue() } else { 0 };
        let subtitles = if self.choosing && now - self.choice_at <= TIMEOUT {
            0
        } else {
            self.choosing = false;
            self.subtitles = self.issue();
            self.subtitles
        };
        Tracks {
            chapters: self.chapters,
            subtitles,
            fresh,
        }
    }
}

/// # Safety
/// Borrow the window's exclusive media state for one half-second tick.
#[no_mangle]
pub unsafe extern "C" fn phantom_media_tick(state: *mut State, watched: bool, held: bool) -> bool {
    let state = unsafe { &mut *state };
    state.odd = !state.odd;
    watched || held || !state.odd
}

// A slow caption read needs only a timeout wake. The reply restores the
// normal cadence relative to request time. A paused video still observes
// track changes, and a seek invalidates text from the previous playhead.
/// # Safety
/// Borrow one player's state exclusively for this scheduling decision.
#[no_mangle]
pub unsafe extern "C" fn phantom_caption_delay(
    state: *mut State,
    now: f64,
    playing: bool,
    refresh: bool,
) -> f64 {
    let state = unsafe { &mut *state };
    if refresh {
        state.words = 0;
        return 0.2;
    }
    let interval = if state.words != 0 {
        TIMEOUT + 0.01
    } else if playing {
        0.2
    } else {
        1.0
    };
    (interval - (now - state.words_at).max(0.0)).max(0.01)
}

#[test]
fn paused_and_busy_caption_reads_leave_the_audio_clock_alone() {
    let mut s = State::default();
    let progress = s.read(PROGRESS, 4., 0.);
    let words = s.read(WORDS, 4., 0.);
    assert!(unsafe { phantom_caption_delay(&mut s, 4., true, false) } > TIMEOUT);
    assert!(s.settle(WORDS, words));
    assert!(unsafe { phantom_caption_delay(&mut s, 4.1, false, false) } > 0.8);
    assert!(unsafe { phantom_caption_delay(&mut s, 4.1, true, false) } < 0.11);
    let old = s.read(WORDS, 5., 0.);
    assert_eq!(
        unsafe { phantom_caption_delay(&mut s, 5., false, true) },
        0.2
    );
    assert!(!s.settle(WORDS, old));
    assert!(s.settle(PROGRESS, progress));
}

/// # Safety
/// Borrow the window's exclusive media state on caption visibility changes.
#[no_mangle]
pub unsafe extern "C" fn phantom_media_captions(
    state: *mut State,
    available: bool,
    visible: bool,
    enabled: bool,
) -> bool {
    if available && visible && enabled {
        return true;
    }
    // A reply from before a tuck or a toggle must not redraw old words
    // on resume. Keep progress, chapter and track-selection reads alive.
    unsafe { &mut *state }.words = 0;
    false
}

/// # Safety
/// Borrow a live exclusive state. Times use the host's monotonic clock.
#[no_mangle]
pub unsafe extern "C" fn phantom_media_read(
    state: *mut State,
    channel: u8,
    now: f64,
    settling: f64,
) -> u64 {
    unsafe { &mut *state }.read(channel, now, settling)
}

/// # Safety
/// Borrow a live exclusive state. A late answer cannot release a newer read.
#[no_mangle]
pub unsafe extern "C" fn phantom_media_settle(state: *mut State, channel: u8, ticket: u64) -> bool {
    unsafe { &mut *state }.settle(channel, ticket)
}

/// # Safety
/// Borrow a live exclusive state. Zero tickets suppress the corresponding read.
#[no_mangle]
pub unsafe extern "C" fn phantom_media_tracks(
    state: *mut State,
    now: f64,
    length: f64,
    empty: bool,
    near: bool,
) -> Tracks {
    unsafe { &mut *state }.tracks(now, length, empty, near)
}

/// # Safety
/// Borrow a live exclusive state. Keep the serial across document changes so
/// a late reply can never satisfy the first request for the next document.
#[no_mangle]
pub unsafe extern "C" fn phantom_media_reset(state: *mut State, progress_only: bool) {
    let state = unsafe { &mut *state };
    if progress_only {
        state.progress = 0;
    } else {
        *state = State {
            serial: state.serial,
            odd: state.odd,
            ..State::default()
        };
    }
}
