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
