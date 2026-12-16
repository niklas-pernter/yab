//! Page presentation owns only short-lived markers and refresh timing.
//! The host validates view ownership and privacy on every handoff.
use super::{browser::IdWrapper, read, write};
use std::collections::HashMap;

type Id = [u8; 16];

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Opening {
    id: Id,
    time: f64,
}

#[derive(Default)]
pub struct Openings {
    by_tab: HashMap<Id, f64>,
    earliest: Option<f64>,
}

impl Openings {
    // A replacement or removal can leave this bound early, never late.
    // Don't scan the other windows' live markers on every presentation.
    fn prune(&mut self, now: f64) {
        if self.earliest.is_none_or(|time| now - time < 1.0) {
            return;
        }
        self.earliest = None;
        self.by_tab.retain(|_, time| {
            if now - *time < 1.0 {
                self.earliest = Some(self.earliest.unwrap_or(*time).min(*time));
                true
            } else {
                false
            }
        });
    }

    fn insert(&mut self, id: Id, time: f64) {
        self.earliest = Some(self.earliest.unwrap_or(time).min(time));
        self.by_tab.insert(id, time);
    }

    fn check(&mut self, id: Option<Id>, now: f64, consume: bool) -> bool {
        self.prune(now);
        let Some(owner) = id else { return false };
        if !consume {
            return self.by_tab.contains_key(&owner);
        }
        let opened = self.by_tab.remove(&owner).is_some();
        if self.by_tab.is_empty() {
            self.earliest = None;
        }
        opened
    }
}

#[no_mangle]
pub extern "C" fn phantom_stage_openings_new() -> *mut Openings {
    Box::into_raw(Box::new(Openings::default()))
}

/// # Safety
/// Release once after the last access to the handle.
#[no_mangle]
pub unsafe extern "C" fn phantom_stage_openings_free(ptr: *mut Openings) {
    if !ptr.is_null() {
        drop(unsafe { Box::from_raw(ptr) });
    }
}

/// # Safety
/// Exclusively borrow a live set of openings.
#[no_mangle]
pub unsafe extern "C" fn phantom_stage_openings_mark(ptr: *mut Openings, id: IdWrapper, now: f64) {
    let Some(table) = (unsafe { ptr.as_mut() }) else {
        return;
    };
    table.prune(now);
    table.insert(id.bytes, now);
}

/// # Safety
/// Exclusively borrow a live set and a separate readable ID or null.
/// Even a non-web page consumes its own marker before checking its type.
#[no_mangle]
pub unsafe extern "C" fn phantom_stage_openings_check(
    ptr: *mut Openings,
    owner: *const IdWrapper,
    now: f64,
    consume: bool,
) -> bool {
    let Some(table) = (unsafe { ptr.as_mut() }) else {
        return false;
    };
    table.check(unsafe { owner.as_ref() }.map(|o| o.bytes), now, consume)
}

/// # Safety
/// Borrow a live set and a disjoint initialized writable buffer. Capacity
/// zero requests only the number of markers. Snapshots preserve ages.
#[no_mangle]
pub unsafe extern "C" fn phantom_stage_openings_copy(
    ptr: *const Openings,
    output: *mut Opening,
    capacity: usize,
) -> usize {
    let Some(table) = (unsafe { ptr.as_ref() }) else {
        return 0;
    };
    if capacity >= table.by_tab.len() {
        for (slot, (&id, &time)) in unsafe { write(output, table.by_tab.len()) }
            .iter_mut()
            .zip(&table.by_tab)
        {
            *slot = Opening { id, time };
        }
    }
    table.by_tab.len()
}

/// # Safety
/// Exclusively borrow a live set and a separate readable snapshot.
#[no_mangle]
pub unsafe extern "C" fn phantom_stage_openings_restore(
    ptr: *mut Openings,
    entries: *const Opening,
    count: usize,
) {
    let Some(table) = (unsafe { ptr.as_mut() }) else {
        return;
    };
    *table = Openings::default();
    for entry in unsafe { read(entries, count) } {
        table.insert(entry.id, entry.time);
    }
}

// Stage capture is strictly within half a point. This is independent of
// comparing an existing cache entry with the destination's viewport.
#[no_mangle]
pub extern "C" fn phantom_stage_still(
    held: bool,
    previewing: bool,
    device: bool,
    away: bool,
    width_delta: f64,
    height_delta: f64,
) -> bool {
    !held && !previewing && !device && !away && width_delta.abs() < 0.5 && height_delta.abs() < 0.5
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Target {
    asleep: bool,
    blank: bool,
    gone: bool,
    floating: bool,
    device: bool,
    failed: bool,
    untrusted: bool,
    covered: bool,
}

#[no_mangle]
pub extern "C" fn phantom_stage_switch(tab: Target) -> bool {
    !tab.asleep
        && !tab.blank
        && !tab.gone
        && !tab.floating
        && !tab.device
        && !tab.failed
        && !tab.untrusted
        && !tab.covered
}

#[repr(C)]
#[derive(Debug, PartialEq)]
pub struct Plan {
    opened: bool,
    web: bool,
    remote: bool,
}

// A woken page's own frame wins over the one-shot opening marker. A
// normal WebKit switch can keep the old surface until first paint. A
// remote renderer needs a frame callback only if a still covers it.
#[no_mangle]
pub extern "C" fn phantom_stage_plan(
    opening: bool,
    still: bool,
    leaving: bool,
    webkit: bool,
    chromium: bool,
) -> Plan {
    let opened = webkit && opening && !still;
    Plan {
        opened,
        web: webkit && !opened && (leaving || still),
        remote: chromium && still,
    }
}

#[repr(C)]
#[derive(Default)]
pub struct Clock {
    settled: f64,
    refreshed: f64,
    pending: bool,
}

#[repr(C)]
#[derive(Debug, Default, PartialEq)]
pub struct Tick {
    wait: f64,
    capture: bool,
}

impl Tick {
    fn after(wait: f64) -> Self {
        Self {
            wait: wait.max(0.05),
            capture: false,
        }
    }
}

impl Clock {
    fn moved(&mut self, now: f64, delay: f64) -> Tick {
        self.settled = self.settled.max(now + delay);
        if self.pending {
            return Tick::default();
        }
        self.pending = true;
        Tick::after(delay)
    }

    fn fire(&mut self, now: f64, ready: bool) -> Tick {
        if !self.pending {
            return Tick::default();
        }
        let due = self.settled.max(self.refreshed + 2.0);
        if now < due - 0.01 {
            return Tick::after(due - now);
        }
        self.pending = false;
        // Charge a media probe only for the same owner, after all paint
        // waits. A delayed callback for the previous page must not count.
        if ready {
            self.refreshed = now;
        }
        Tick {
            wait: 0.0,
            capture: ready,
        }
    }
}

/// # Safety
/// Exclusively borrow an initialized, per-stage refresh clock.
#[no_mangle]
pub unsafe extern "C" fn phantom_stage_refresh(
    clock: *mut Clock,
    now: f64,
    delay: f64,
    tick: bool,
    ready: bool,
) -> Tick {
    let Some(clock) = (unsafe { clock.as_mut() }) else {
        return Tick::default();
    };
    if tick {
        clock.fire(now, ready)
    } else {
        clock.moved(now, delay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_shot_openings_coexist_refresh_and_expire_at_one_second() {
        let mut openings = Openings::default();
        let a = [11; 16];
        let b = [22; 16];
        openings.insert(a, 100.);
        openings.insert(b, 100.25);
        openings.insert(a, 100.5);
        assert!(!openings.check(None, 101., true));
        assert_eq!(openings.earliest, Some(100.25));
        assert!(openings.check(Some(b), 101.249, false));
        assert!(!openings.check(Some(b), 101.25, true));
        assert!(openings.check(Some(a), 101.3, false));
        assert!(openings.check(Some(a), 101.3, true));
        assert!(!openings.check(Some(a), 101.3, true));
        assert!(openings.by_tab.is_empty());
    }

    #[test]
    fn copy_and_restore_preserve_ages_and_short_output_is_untouched() {
        let mut table = Openings::default();
        let entries = [
            Opening {
                id: [1; 16],
                time: 10.0,
            },
            Opening {
                id: [2; 16],
                time: 11.0,
            },
        ];
        let mut out = [Opening {
            id: [0; 16],
            time: 0.,
        }; 2];
        unsafe {
            phantom_stage_openings_restore(&mut table, entries.as_ptr(), entries.len());
            assert_eq!(phantom_stage_openings_copy(&table, out.as_mut_ptr(), 1), 2);
            assert_eq!(out[0].time, 0.0);
            assert_eq!(phantom_stage_openings_copy(&table, out.as_mut_ptr(), 2), 2);
            out.sort_by_key(|entry| entry.id);
            assert_eq!(out.map(|e| e.time), [10.0, 11.0]);
            phantom_stage_openings_mark(&mut table, IdWrapper { bytes: [3; 16] }, 11.5);
            assert_eq!(table.by_tab.len(), 2);
            assert!(table.by_tab.contains_key(&[2; 16]));
            assert!(table.by_tab.contains_key(&[3; 16]));
        }
    }

    #[test]
    fn capture_uses_strict_geometry_and_rejects_adjusted_viewports() {
        let still = phantom_stage_still;
        assert!(still(false, false, false, false, -0.499, 0.499));
        for d in [0.5, -0.5, f64::NAN, f64::INFINITY] {
            assert!(!still(false, false, false, false, d, 0.));
            assert!(!still(false, false, false, false, 0., d));
        }
        for i in 0..4 {
            assert!(!still(i == 0, i == 1, i == 2, i == 3, 0., 0.));
        }
    }

    #[test]
    fn immediate_switch_needs_an_unobstructed_current_tab() {
        assert!(phantom_stage_switch(Target::default()));
        for i in 0..8 {
            assert!(!phantom_stage_switch(Target {
                asleep: i == 0,
                blank: i == 1,
                gone: i == 2,
                floating: i == 3,
                device: i == 4,
                failed: i == 5,
                untrusted: i == 6,
                covered: i == 7,
            }));
        }
    }

    #[test]
    fn still_precedes_opening_and_remote_never_waits_for_webkit() {
        for leaving in [false, true] {
            let plan = phantom_stage_plan;
            assert_eq!(
                plan(true, true, leaving, true, false),
                Plan {
                    opened: false,
                    web: true,
                    remote: false
                }
            );
            assert_eq!(
                plan(true, false, leaving, true, false),
                Plan {
                    opened: true,
                    web: false,
                    remote: false
                }
            );
            assert_eq!(
                plan(false, false, leaving, true, false),
                Plan {
                    opened: false,
                    web: leaving,
                    remote: false
                }
            );
            assert_eq!(
                plan(false, true, leaving, false, true),
                Plan {
                    opened: false,
                    web: false,
                    remote: true
                }
            );
            assert_eq!(
                plan(false, false, leaving, false, true),
                Plan {
                    opened: false,
                    web: false,
                    remote: false
                }
            );
        }
    }

    #[test]
    fn scroll_burst_owns_one_timer_then_throttles_capture() {
        let mut clock = Clock::default();
        assert_eq!(clock.moved(10., 1.), Tick::after(1.));
        assert_eq!(clock.moved(10.25, 1.), Tick::default());
        assert_eq!(clock.moved(10.50, 0.), Tick::default());
        assert_eq!(clock.fire(11., true), Tick::after(0.25));
        assert!(clock.fire(11.25, true).capture);
        assert_eq!(
            clock.moved(11.5, 0.),
            Tick {
                wait: 0.05,
                capture: false
            }
        );
        assert_eq!(clock.fire(11.75, true), Tick::after(1.5));
        assert!(clock.fire(13.25, true).capture);
        assert_eq!(clock.fire(13.25, true), Tick::default());
    }

    #[test]
    fn stale_owner_does_not_charge_next_tabs_refresh() {
        let mut clock = Clock::default();
        clock.moved(8., 0.25);
        assert_eq!(clock.fire(8.25, false), Tick::default());
        assert_eq!(clock.moved(8.5, 0.25), Tick::after(0.25));
        assert!(clock.fire(8.75, true).capture);
    }
}
