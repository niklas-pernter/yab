//! Tab identities and monotonic times only. Views, locations, request bodies
//! and form data remain in the native process.
use super::{services::phantom_crashes, write};
use std::collections::HashMap;

#[derive(Default)]
pub struct PageEnds {
    history: HashMap<[u8; 16], Vec<f64>>,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EndedPage {
    id: [u8; 16],
    requested: bool,
    again: bool,
}

impl PageEnds {
    fn settle(&mut self, batch: &mut [EndedPage], now: f64, window: f64, limit: usize) {
        self.history
            .retain(|_, times| times.last().is_some_and(|last| now - last < window));
        let Some(first) = batch.first() else { return };
        // Multiple notifications for one tab still describe an isolated
        // failure. A different tab implicates a shared process or resource.
        let alone = batch.iter().all(|event| event.id == first.id);
        for end in batch {
            end.again = false;
            if !alone || end.requested {
                continue;
            }
            let times = self.history.entry(end.id).or_default();
            times.push(now);
            // Reuse the bounded rolling-window policy on this owned buffer.
            let count =
                unsafe { phantom_crashes(times.as_mut_ptr(), times.len(), now, window, limit) };
            times.truncate(count);
            end.again = count >= limit;
        }
    }
}

#[no_mangle]
pub extern "C" fn phantom_page_ends_new() -> *mut PageEnds {
    Box::into_raw(Box::new(PageEnds::default()))
}

/// # Safety
/// Release a window's page history once, after its last settlement.
#[no_mangle]
pub unsafe extern "C" fn phantom_page_ends_free(ptr: *mut PageEnds) {
    if !ptr.is_null() {
        drop(unsafe { Box::from_raw(ptr) });
    }
}

/// # Safety
/// Exclusively borrow a live history and a separate writable batch of count records.
#[no_mangle]
pub unsafe extern "C" fn phantom_page_ends_settle(
    ptr: *mut PageEnds,
    events: *mut EndedPage,
    count: usize,
    now: f64,
    window: f64,
    limit: usize,
) {
    let history = unsafe { &mut *ptr };
    history.settle(unsafe { write(events, count) }, now, window, limit);
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Termination {
    chromium: bool,
    requested: bool,
    ending: bool,
    outgrown: bool,
    halting: bool,
    settled: bool,
    repeated: bool,
    active: bool,
    blank: bool,
}

#[no_mangle]
pub extern "C" fn phantom_page_termination(event: Termination) -> u8 {
    if event.chromium {
        // Only a browser-initiated reload supersedes the native crash UI.
        return if event.ending || event.requested {
            1
        } else {
            2
        };
    }
    if event.ending {
        1
    } else if event.outgrown {
        3
    } else if event.halting {
        4
    } else if !event.settled {
        0
    } else if event.repeated {
        5
    } else if event.active && !event.blank {
        1
    } else {
        6
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Revival {
    gone: bool,
    webkit: bool,
    stale: bool,
    blank: bool,
    pending: bool,
    loading: bool,
    failed: bool,
    hollow: bool,
    address: bool,
    reported: bool,
}

#[no_mangle]
pub extern "C" fn phantom_page_revival(page: Revival) -> u8 {
    if page.gone {
        return 0;
    }
    // An explicit recovery may have interrupted a load and clears its error.
    // A mere selection must never replace it or a crash-loop warning.
    if page.reported {
        return match (page.address, page.webkit, page.pending) {
            (true, true, false) => 4,
            (true, false, _) => 5,
            _ => 0,
        };
    }
    if page.pending || page.failed {
        0
    } else if page.stale {
        1
    } else if !page.webkit || page.blank || page.loading {
        0
    } else if page.hollow && page.address {
        2
    } else {
        3
    }
}

#[repr(C)]
#[derive(Default)]
pub struct PageLoad {
    delay: f64,
    retry: usize,
    window: bool,
    poll: bool,
    restore: bool,
    open: bool,
}

#[no_mangle]
pub extern "C" fn phantom_page_load(
    tries: usize,
    attached: bool,
    wait_window: bool,
    history: bool,
    behind: bool,
) -> PageLoad {
    const MAX: usize = 50;
    if !attached && tries == 0 && wait_window {
        PageLoad {
            delay: 1.,
            retry: MAX,
            window: true,
            ..Default::default()
        }
    } else if !attached && tries < MAX {
        PageLoad {
            delay: 0.02,
            retry: tries + 1,
            poll: true,
            ..Default::default()
        }
    } else {
        // Restoring interaction state normally navigates on its own. Only a
        // saved state that trails the target address needs an explicit open.
        PageLoad {
            delay: 1.5,
            restore: history,
            open: !history || behind,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: u8, requested: bool) -> EndedPage {
        EndedPage {
            id: [id; 16],
            requested,
            again: false,
        }
    }

    #[test]
    fn company_and_requested_events_do_not_affect_isolated_history() {
        let mut ends = PageEnds::default();
        let mut first = [event(1, false); 2];
        ends.settle(&mut first, 0., 60., 3);
        assert!(!first[1].again);
        let mut shared = [event(1, false), event(2, true)];
        ends.settle(&mut shared, 1., 60., 3);
        assert!(!shared.iter().any(|p| p.again));
        let mut same = [event(1, true), event(1, false)];
        ends.settle(&mut same, 59., 60., 3);
        assert!(!same[0].again && same[1].again);
        ends.settle(&mut same, 60., 60., 3);
        assert!(!same[1].again);
        assert_eq!(ends.history.len(), 1);
        ends.settle(&mut [], 120., 60., 3);
        assert!(ends.history.is_empty());
    }

    #[test]
    fn crash_history_is_per_window_and_bounded_after_manual_retries() {
        let mut a = PageEnds::default();
        let mut b = PageEnds::default();
        let mut batch = [event(1, false)];
        for i in 0..100 {
            a.settle(&mut batch, i as f64, 60., 3);
            assert_eq!(batch[0].again, i >= 2);
        }
        assert_eq!(a.history[&[1; 16]].len(), 3);
        b.settle(&mut batch, 99., 60., 3);
        assert!(!batch[0].again);
    }

    #[test]
    fn native_crash_ui_and_intentional_webkit_stops_take_priority() {
        let end = |e| phantom_page_termination(e);
        let mut e = Termination::default();
        assert_eq!(end(e), 0);
        e.halting = true;
        assert_eq!(end(e), 4);
        e.outgrown = true;
        assert_eq!(end(e), 3);
        e.ending = true;
        assert_eq!(end(e), 1);
        e.chromium = true;
        assert_eq!(end(e), 1);
        e.ending = false;
        assert_eq!(end(e), 2);
        e.requested = true;
        assert_eq!(end(e), 1);
        let mut settled = Termination {
            settled: true,
            ..Default::default()
        };
        assert_eq!(end(settled), 6);
        settled.active = true;
        assert_eq!(end(settled), 1);
        settled.blank = true;
        assert_eq!(end(settled), 6);
        settled.repeated = true;
        assert_eq!(end(settled), 5);
    }

    #[test]
    fn selection_never_replaces_a_stopped_page_or_starts_a_remote_view() {
        let web = Revival {
            webkit: true,
            address: true,
            ..Default::default()
        };
        let pick = |e| phantom_page_revival(e);
        assert_eq!(pick(web), 3);
        assert_eq!(
            pick(Revival {
                hollow: true,
                ..web
            }),
            2
        );
        assert_eq!(pick(Revival { stale: true, ..web }), 1);
        assert_eq!(
            pick(Revival {
                failed: true,
                hollow: true,
                ..web
            }),
            0
        );
        assert_eq!(
            pick(Revival {
                pending: true,
                stale: true,
                ..web
            }),
            0
        );
        assert_eq!(
            pick(Revival {
                loading: true,
                ..web
            }),
            0
        );
        let remote = Revival {
            webkit: false,
            ..web
        };
        assert_eq!(pick(remote), 0);
        assert_eq!(
            pick(Revival {
                reported: true,
                ..remote
            }),
            5
        );
        assert_eq!(
            pick(Revival {
                reported: true,
                ..web
            }),
            4
        );
        assert_eq!(
            pick(Revival {
                reported: true,
                gone: true,
                ..web
            }),
            0
        );
    }

    #[test]
    fn history_is_not_replayed_as_an_extra_navigation() {
        let wait = phantom_page_load(0, false, true, true, false);
        assert!(wait.window && !wait.open && !wait.restore);
        let poll = phantom_page_load(49, false, true, true, false);
        assert!(poll.poll && poll.retry == wait.retry);
        let load = phantom_page_load(wait.retry, false, true, true, false);
        assert!(load.restore && !load.open && !load.poll);
        let behind = phantom_page_load(0, true, true, true, true);
        assert!(behind.restore && behind.open);
        let direct = phantom_page_load(0, true, true, false, false);
        assert!(!direct.restore && direct.open);
    }
}
