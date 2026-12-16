//! A page's clock takes precedence over WebKit's last session time.
//! Repeated reports with no observable change do not restage the player.

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Clock {
    duration: f64,
    elapsed: f64,
    stamp: f64,
    behind: f64,
    span: f64,
    playing: bool,
    live: bool,
    ad: bool,
    quiet: bool,
    catching: bool,
    loops: bool,
    next: bool,
    previous: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Reading {
    elapsed: f64,
    duration: f64,
    edge: f64,
    start: f64, // negative if the page did not supply the oldest point
    live: bool,
    ad: bool,
    muted: bool,
    waiting: bool,
    loops: bool,
    next: bool,
    previous: bool,
}

#[repr(C)]
pub struct Update {
    clock: Clock,
    changed: bool,
    page_media: bool,
}

impl Clock {
    fn update(self, clock: Clock, page_media: bool) -> Update {
        Update {
            clock,
            changed: clock != self,
            page_media,
        }
    }

    fn at_edge(self, now: f64, near: f64) -> bool {
        let drift = if self.playing {
            0.0
        } else {
            (now - self.stamp).max(0.0)
        };
        self.live && (self.catching || self.behind + drift < near)
    }
}

#[no_mangle]
pub extern "C" fn phantom_tune_native(before: Clock, duration: f64, page_media: bool) -> Update {
    let mut clock = before;
    // YouTube's duration can be an hour beyond the actual live edge.
    if !before.live {
        if duration == f64::INFINITY && !page_media {
            clock.live = true;
            clock.duration = 0.0;
            clock.behind = 0.0;
            clock.span = 0.0;
        } else if duration.is_finite() && duration > 0.0 {
            clock.duration = duration;
        }
    }
    before.update(clock, page_media)
}

#[no_mangle]
pub extern "C" fn phantom_tune_page(before: Clock, page: Reading, now: f64, near: f64) -> Update {
    let mut clock = before;
    let page_media = page.elapsed.is_finite() && page.elapsed >= 0.0;
    let has_length = page.duration.is_finite() && page.duration > 0.0;
    clock.next = page.next;
    clock.previous = page.previous;
    // Some MSE players report loop even when held at the last frame.
    clock.loops = page.loops && !(has_length && page.elapsed >= page.duration - 0.25);
    if page.ad && before.live {
        clock.ad = true;
        clock.quiet = page.muted;
        return before.update(clock, page_media);
    }
    if !page_media {
        return before.update(clock, false);
    }

    clock.ad = false;
    clock.elapsed = page.elapsed;
    clock.stamp = now;
    clock.live = page.live && page.edge.is_finite();
    if clock.live {
        clock.duration = 0.0;
        clock.behind = (page.edge - page.elapsed).max(0.0);
        clock.span = if page.start.is_finite() && page.start >= 0.0 {
            (page.edge - page.start).max(0.0)
        } else {
            0.0
        };
        clock.catching = page.waiting && before.at_edge(now, near);
    } else {
        clock.catching = false;
        if before.live {
            clock.duration = 0.0;
        }
        if has_length && clock.duration == 0.0 {
            clock.duration = page.duration;
        }
        // No need to move a paused video's time origin on every reread.
        // A paused live stream, in contrast, still falls behind its edge.
        if !before.live && !before.playing && before.elapsed == page.elapsed {
            clock.stamp = before.stamp;
        }
    }
    before.update(clock, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ads_never_replace_the_broadcast_clock() {
        let live = Clock {
            live: true,
            elapsed: 1200.,
            stamp: 700.,
            behind: 12.,
            span: 180.,
            ..Clock::default()
        };
        let ad = Reading {
            ad: true,
            muted: true,
            elapsed: 5.,
            duration: 15.,
            ..Reading::default()
        };
        let first = phantom_tune_page(live, ad, 705., 40.);
        assert_eq!(
            first.clock,
            Clock {
                ad: true,
                quiet: true,
                ..live
            }
        );
        assert!(!phantom_tune_page(first.clock, ad, 706., 40.).changed);
    }

    #[test]
    fn stall_uses_the_previous_lag_including_time_paused() {
        let live = Clock {
            live: true,
            stamp: 20.,
            behind: 10.,
            ..Clock::default()
        };
        let page = Reading {
            elapsed: 90.,
            edge: 100.,
            start: -1.,
            live: true,
            waiting: true,
            ..Reading::default()
        };
        let early = phantom_tune_page(live, page, 49., 40.).clock;
        assert!(early.catching);
        assert_eq!(early.span, 0.);
        assert!(!phantom_tune_page(live, page, 50., 40.).clock.catching);
        assert!(phantom_tune_page(early, page, 95., 40.).clock.catching);
    }

    #[test]
    fn recording_restores_length_and_stops_looping_at_end() {
        let live = Clock {
            live: true,
            catching: true,
            loops: true,
            ..Clock::default()
        };
        let page = Reading {
            elapsed: 59.75,
            duration: 60.,
            loops: true,
            ..Reading::default()
        };
        let result = phantom_tune_page(live, page, 80., 40.);
        assert_eq!(result.clock.duration, 60.);
        assert!(!result.clock.catching && !result.clock.live && !result.clock.loops);
        assert!(!phantom_tune_page(result.clock, page, 90., 40.).changed);
        let replay = Reading {
            elapsed: 1.,
            ..page
        };
        let reread = phantom_tune_page(result.clock, replay, 91., 40.);
        assert!(reread.changed && reread.clock.loops);
    }

    #[test]
    fn native_endless_only_counts_without_an_element() {
        let old = Clock {
            duration: 10.,
            ..Clock::default()
        };
        assert!(!phantom_tune_native(old, f64::INFINITY, true).changed);
        assert!(!phantom_tune_native(old, f64::NAN, false).changed);
        let hidden = phantom_tune_page(
            old,
            Reading {
                elapsed: -1.,
                ..Reading::default()
            },
            50.,
            40.,
        );
        assert!(!hidden.changed && !hidden.page_media);
        let live = phantom_tune_native(hidden.clock, f64::INFINITY, hidden.page_media).clock;
        assert!(live.live && live.duration == 0.);
        assert!(!phantom_tune_native(live, 3600., false).changed);
    }
}
