//! Cross-window transfers. Eligibility and stand-in decisions are separate
//! from page ownership. No page, browsing data or shell is copied.
use std::ffi::c_void;

#[derive(Debug, PartialEq)]
#[repr(u8)]
pub enum Route {
    Deny,
    Direct,
    Kept,
    Pin,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Request {
    automatic: bool,
    blocked: bool,
    normal: bool,
    same_space: bool,
    shared: bool,
    private: bool,
    split: bool,
    call: bool,
    asleep: bool,
    listed: bool,
    terminal: bool,
}

#[no_mangle]
pub extern "C" fn phantom_window_move(r: Request) -> Route {
    if r.blocked || !r.normal || r.private || r.split {
        return Route::Deny;
    }
    if r.automatic {
        if !r.asleep || r.terminal {
            Route::Deny
        } else if r.shared {
            Route::Pin
        } else if r.listed {
            Route::Kept
        } else {
            Route::Deny
        }
    } else if !r.same_space || r.shared || r.call {
        Route::Deny
    } else if r.listed && !r.terminal {
        Route::Kept
    } else {
        Route::Direct
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Candidate {
    shared: bool,
    same_space: bool,
    same_store: bool,
    listed: bool,
    call: bool,
    asleep: bool,
    built: bool,
    private: bool,
    bench: bool,
    guest: bool,
    split: bool,
    terminal: bool,
}

#[derive(Debug, PartialEq)]
#[repr(u8)]
pub enum Match {
    Skip,
    Stop,
    Kept,
    Pin,
}

// Swift prefilters by the requested UUID. A global pin's UUID can be
// another space's local key, so its scope still matters. A split at the
// first live match rejects that window, not the rest of the windows.
#[no_mangle]
pub extern "C" fn phantom_handoff_match(automatic: bool, pin: bool, tab: Candidate) -> Match {
    if pin != tab.shared || (!pin && !tab.same_space) {
        return Match::Skip;
    }
    if !automatic {
        if tab.terminal {
            return Match::Stop;
        }
        if !tab.listed {
            return Match::Skip;
        }
        // An explicit move can replace a dormant copy, never tear down
        // another window's active document, pair, call or terminal.
        return if !tab.asleep
            || tab.built
            || tab.split
            || tab.call
            || tab.private
            || tab.guest
            || tab.bench
        {
            Match::Stop
        } else {
            Match::Kept
        };
    }
    if !tab.same_store
        || tab.asleep
        || !tab.built
        || tab.private
        || tab.guest
        || tab.bench
        || tab.terminal
        || (!pin && !tab.listed && !tab.call)
    {
        Match::Skip
    } else if tab.split {
        Match::Stop
    } else if pin {
        Match::Pin
    } else {
        Match::Kept
    }
}

fn landing(
    count: usize,
    departed: usize,
    stand: bool,
    active: bool,
    mut available: impl FnMut(usize) -> bool,
) -> usize {
    if !active {
        return if count == 0 { count } else { usize::MAX };
    }
    // The old slot now contains the next tab, or a new dormant stand-in.
    // Probe right before left without first allocating a filtered row.
    let start = departed.min(count);
    let right = start.saturating_add(usize::from(stand));
    (right..count)
        .chain((0..start).rev())
        .find(|&i| available(i))
        .unwrap_or(count)
}

type Available = unsafe extern "C" fn(*const c_void, usize) -> bool;

/// # Safety
/// Context is borrowed only for synchronous slot queries below count.
/// Count means show the field, SIZE_MAX means preserve current selection.
#[no_mangle]
pub unsafe extern "C" fn phantom_handoff_landing(
    count: usize,
    departed: usize,
    stand: bool,
    active: bool,
    context: *const c_void,
    available: Available,
) -> usize {
    landing(count, departed, stand, active, |i| unsafe {
        available(context, i)
    })
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Arrival {
    count: usize,
    replacement: usize,
    normal: bool,
    private: bool,
    selecting: bool,
    replacing: bool,
    front: bool,
    blank: bool,
    protected: bool,
}

#[derive(Debug, PartialEq)]
#[repr(u8)]
pub enum Placement {
    Deny,
    Append,
    ClearBlank,
    Replace,
    ReplaceFront,
}

#[no_mangle]
pub extern "C" fn phantom_window_arrival(a: Arrival) -> Placement {
    if !a.normal && !a.private {
        Placement::Deny
    } else if a.replacing && a.replacement < a.count && !a.protected {
        if a.front {
            Placement::ReplaceFront
        } else {
            Placement::Replace
        }
    } else if !a.replacing && a.count == 1 && a.blank && a.selecting && !a.protected {
        Placement::ClearBlank
    } else {
        // A mirror can disappear while writing the source's session. Keep
        // the incoming object, even when the old position is no longer safe.
        Placement::Append
    }
}

#[derive(Debug, PartialEq)]
#[repr(u8)]
pub enum Focus {
    Background,
    Restage,
    Select,
}

#[no_mangle]
pub extern "C" fn phantom_window_focus(selecting: bool, has_active: bool, current: bool) -> Focus {
    if !selecting && has_active {
        Focus::Background
    } else if current {
        Focus::Restage
    } else {
        Focus::Select
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_moves_keep_terminals_intact_and_refuse_calls_private_tabs_or_splits() {
        let r = Request {
            normal: true,
            same_space: true,
            listed: true,
            ..Default::default()
        };
        assert_eq!(phantom_window_move(r), Route::Kept);
        assert_eq!(
            phantom_window_move(Request {
                terminal: true,
                ..r
            }),
            Route::Direct
        );
        for forbidden in [
            Request { shared: true, ..r },
            Request { private: true, ..r },
            Request { call: true, ..r },
            Request { split: true, ..r },
            Request {
                same_space: false,
                ..r
            },
            Request { normal: false, ..r },
            Request { blocked: true, ..r },
        ] {
            assert_eq!(phantom_window_move(forbidden), Route::Deny);
        }
        let automatic = Request {
            automatic: true,
            asleep: true,
            ..r
        };
        assert_eq!(phantom_window_move(automatic), Route::Kept);
        assert_eq!(
            phantom_window_move(Request {
                shared: true,
                ..automatic
            }),
            Route::Pin
        );
        assert_eq!(
            phantom_window_move(Request {
                terminal: true,
                ..automatic
            }),
            Route::Deny
        );
    }

    #[test]
    fn live_call_can_follow_a_sleeper_but_scope_store_and_guest_rules_still_apply() {
        let live = Candidate {
            same_store: true,
            same_space: true,
            built: true,
            call: true,
            ..Default::default()
        };
        assert_eq!(phantom_handoff_match(true, false, live), Match::Kept);
        assert_eq!(
            phantom_handoff_match(
                true,
                false,
                Candidate {
                    split: true,
                    ..live
                }
            ),
            Match::Stop
        );
        for denied in [
            Candidate {
                same_store: false,
                ..live
            },
            Candidate {
                same_space: false,
                ..live
            },
            Candidate {
                built: false,
                ..live
            },
            Candidate {
                guest: true,
                ..live
            },
            Candidate {
                asleep: true,
                ..live
            },
            Candidate {
                private: true,
                ..live
            },
            Candidate {
                bench: true,
                ..live
            },
            Candidate {
                terminal: true,
                ..live
            },
            Candidate {
                call: false,
                ..live
            },
        ] {
            assert_eq!(phantom_handoff_match(true, false, denied), Match::Skip);
        }
        let pin = Candidate {
            shared: true,
            same_space: false,
            call: false,
            ..live
        };
        assert_eq!(phantom_handoff_match(true, true, pin), Match::Pin);
        assert_eq!(phantom_handoff_match(true, false, pin), Match::Skip);
        assert_eq!(
            phantom_handoff_match(
                true,
                true,
                Candidate {
                    same_store: false,
                    ..pin
                }
            ),
            Match::Skip
        );
    }

    #[test]
    fn explicit_move_cannot_destroy_a_live_mirror_or_shell() {
        let mirror = Candidate {
            same_space: true,
            listed: true,
            asleep: true,
            ..Default::default()
        };
        assert_eq!(phantom_handoff_match(false, false, mirror), Match::Kept);
        for protected in [
            Candidate {
                asleep: false,
                ..mirror
            },
            Candidate {
                built: true,
                ..mirror
            },
            Candidate {
                terminal: true,
                listed: false,
                ..mirror
            },
            Candidate {
                call: true,
                ..mirror
            },
        ] {
            assert_eq!(phantom_handoff_match(false, false, protected), Match::Stop);
        }
    }

    #[test]
    fn departure_probes_right_then_left_skipping_stand_in_and_stops_at_first_match() {
        let mut probes = Vec::new();
        let result = landing(6, 2, true, true, |i| {
            probes.push(i);
            i == 1
        });
        assert_eq!(result, 1);
        assert_eq!(probes, [3, 4, 5, 1]);
        assert_eq!(landing(6, 2, false, true, |_| true), 2);
        assert_eq!(landing(3, 3, false, true, |_| true), 2);
        assert_eq!(landing(3, 0, false, false, |_| panic!()), usize::MAX);
        assert_eq!(landing(0, 0, false, false, |_| panic!()), 0);
        assert_eq!(landing(1, 0, true, true, |_| panic!()), 1);
    }

    #[test]
    fn arrival_preserves_the_front_slot_and_background_focus() {
        let blank = Arrival {
            normal: true,
            count: 1,
            blank: true,
            selecting: true,
            ..Default::default()
        };
        assert_eq!(phantom_window_arrival(blank), Placement::ClearBlank);
        assert_eq!(
            phantom_window_arrival(Arrival {
                selecting: false,
                ..blank
            }),
            Placement::Append
        );
        assert_eq!(
            phantom_window_arrival(Arrival {
                normal: false,
                ..blank
            }),
            Placement::Deny
        );
        let mirror = Arrival {
            replacing: true,
            front: true,
            ..blank
        };
        assert_eq!(phantom_window_arrival(mirror), Placement::ReplaceFront);
        assert_eq!(
            phantom_window_arrival(Arrival {
                front: false,
                ..mirror
            }),
            Placement::Replace
        );
        assert_eq!(
            phantom_window_arrival(Arrival {
                replacement: 1,
                ..mirror
            }),
            Placement::Append
        );
        assert_eq!(
            phantom_window_arrival(Arrival {
                protected: true,
                ..mirror
            }),
            Placement::Append
        );
        assert_eq!(phantom_window_focus(false, true, true), Focus::Background);
        assert_eq!(phantom_window_focus(false, false, false), Focus::Select);
        assert_eq!(phantom_window_focus(true, false, true), Focus::Restage);
    }
}
