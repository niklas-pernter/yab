//! A pick can redirect to mail, undo the pending frame hold, or start a
//! handoff before rendering. Native effects between those phases can
//! change the window, so only ask about the frame after the stage settles.
use super::read;

#[repr(u8)]
#[derive(Debug, PartialEq)]
pub enum Pick {
    Ignore,
    Mail,
    Cancel,
    Handoff,
    Activate,
}

#[no_mangle]
pub extern "C" fn phantom_page_pick(
    mail: bool,
    current: bool,
    pending: bool,
    asleep: bool,
) -> Pick {
    if mail {
        Pick::Mail
    } else if current {
        if pending {
            Pick::Cancel
        } else {
            Pick::Ignore
        }
    } else if asleep {
        Pick::Handoff
    } else {
        Pick::Activate
    }
}

#[repr(C)]
pub struct Frame {
    timeout: f64,
    webkit: bool,
    chromium: bool,
    capture: bool,
}

// WebKit can hold an already presented frame. A Chromium helper can
// prepare one even when no still was available. Only a synchronous switch
// without an early frame should capture the old page for a live switch.
#[no_mangle]
pub extern "C" fn phantom_page_frame(early: bool, deferred: bool) -> Frame {
    Frame {
        timeout: 0.080,
        webkit: early && deferred,
        chromium: deferred,
        capture: !early,
    }
}

#[no_mangle]
pub extern "C" fn phantom_spare_schedule(
    initial: bool,
    fast: bool,
    custom: bool,
    delay: f64,
) -> f64 {
    if custom {
        delay
    } else {
        match (initial, fast) {
            (true, true) => 0.05,
            (true, false) => 1.0,
            (false, true) => 0.25,
            (false, false) => 1.5,
        }
    }
}

#[repr(C)]
pub struct Renewal {
    retry: f64,
    discard: bool,
}

#[no_mangle]
pub extern "C" fn phantom_spare_renew(hidden: bool, saving: bool, reaching: bool) -> Renewal {
    let discard = hidden || saving;
    Renewal {
        retry: if !discard && reaching { 0.5 } else { 0.0 },
        discard,
    }
}

// A regular open can use a compatible spare. A sleeping page borrowing
// its process is more restricted. Keep store and controller identity in
// Swift. The caller never has to send an address or private page contents.
/// # Safety
/// Lend length bytes of URL scheme, or null with length zero.
#[no_mangle]
pub unsafe extern "C" fn phantom_wake_related(
    borrow: bool,
    extension_url: bool,
    artifact: bool,
    scheme: *const u8,
    length: usize,
) -> bool {
    if extension_url || artifact {
        return false;
    }
    if !borrow {
        return true;
    }
    let scheme = unsafe { read(scheme, length) };
    scheme.eq_ignore_ascii_case(b"http") || scheme.eq_ignore_ascii_case(b"https")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activation::{phantom_hold, phantom_holds, Hold};

    #[test]
    fn mail_precedes_cancellation_and_only_a_new_sleeper_asks_for_handoff() {
        assert_eq!(phantom_page_pick(true, true, true, true), Pick::Mail);
        assert_eq!(phantom_page_pick(false, true, false, true), Pick::Ignore);
        assert_eq!(phantom_page_pick(false, true, true, false), Pick::Cancel);
        assert_eq!(phantom_page_pick(false, false, true, true), Pick::Handoff);
        assert_eq!(phantom_page_pick(false, false, true, false), Pick::Activate);
    }

    #[test]
    fn frame_deadline_cannot_complete_a_cancelled_switch() {
        let target = [1; 16];
        let mut hold = Hold::default();
        unsafe {
            let stale = phantom_hold(&mut hold, &target);
            assert_eq!(phantom_page_pick(false, true, true, false), Pick::Cancel);
            phantom_hold(&mut hold, std::ptr::null());
            let current = phantom_hold(&mut hold, &target);
            assert!(!phantom_holds(&hold, &target, stale));
            assert!(phantom_holds(&hold, &target, current));
        }
        for early in [false, true] {
            for deferred in [false, true] {
                let plan = phantom_page_frame(early, deferred);
                assert_eq!(plan.timeout, 0.08);
                assert_eq!(plan.webkit, early && deferred);
                assert_eq!(plan.chromium, deferred);
                assert_eq!(plan.capture, !early);
            }
        }
    }

    #[test]
    fn warm_delay_distinguishes_first_page_and_refill_and_honors_zero_override() {
        for (initial, fast, seconds) in [
            (true, true, 0.05),
            (true, false, 1.0),
            (false, true, 0.25),
            (false, false, 1.5),
        ] {
            assert_eq!(phantom_spare_schedule(initial, fast, false, 0.0), seconds);
            assert_eq!(phantom_spare_schedule(initial, fast, true, 0.0), 0.0);
        }
        for (hidden, saving) in [(false, true), (true, false), (true, true)] {
            let plan = phantom_spare_renew(hidden, saving, true);
            assert!(plan.discard);
            assert_eq!(plan.retry, 0.0);
        }
        assert_eq!(phantom_spare_renew(false, false, true).retry, 0.5);
        assert_eq!(phantom_spare_renew(false, false, false).retry, 0.0);
    }

    #[test]
    fn restricted_opens_and_non_http_wakes_never_take_the_spare() {
        let check = |borrow, configured, artifact, scheme: &[u8]| unsafe {
            phantom_wake_related(borrow, configured, artifact, scheme.as_ptr(), scheme.len())
        };
        assert!(!check(false, true, false, b""));
        assert!(!check(false, false, true, b""));
        assert!(check(false, false, false, b""));
        assert!(!check(true, true, false, b"https"));
        for scheme in ["http", "HTTPS", "HtTpS"] {
            assert!(check(true, false, false, scheme.as_bytes()));
        }
        for scheme in [
            "",
            "httpx",
            "https:",
            "file",
            "terminal",
            "chrome-extension",
        ] {
            assert!(!check(true, false, false, scheme.as_bytes()));
        }
    }
}
