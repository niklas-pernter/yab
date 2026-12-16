//! Process-wide preview policy. macOS owns every pixel. The cache owns
//! capture lifetimes, recency, eligibility and transitions for those pixels.
use super::{browser::IdWrapper as IdValue, read, write};
use std::collections::HashMap;

type Id = [u8; 16];

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Viewport {
    width: f64,
    height: f64,
    scale: f64,
    zoom: f64,
    magnification: f64,
    scroll: f64,
    dark: bool,
}

// URL equality uses Foundation semantics and stays in the host. A reopened
// tab has no URL or scroll position until the new document is installed.
#[no_mangle]
pub extern "C" fn phantom_frame_match(
    drawn: Viewport,
    now: Viewport,
    same_address: bool,
    loose: bool,
) -> u8 {
    let within = |a: f64, b: f64, limit: f64| (a - b).abs() <= limit;
    if !loose && !same_address {
        1
    } else if !within(drawn.width, now.width, 0.5) || !within(drawn.height, now.height, 0.5) {
        2
    } else if !drawn.scale.is_finite() || drawn.scale <= 0.0 || drawn.scale != now.scale {
        3
    } else if !loose
        && (!within(drawn.zoom, now.zoom, 0.001)
            || !within(drawn.magnification, now.magnification, 0.001))
    {
        4
    } else if drawn.dark != now.dark {
        5
    } else if !loose && !within(drawn.scroll, now.scroll, 1.0) {
        6
    } else {
        0
    }
}

const DROP: u8 = 1;
const REDUCE: u8 = 2;
const HOLD: u8 = 3;
const LOOSEN: u8 = 4;
const FIRM: u8 = 0;
const WARNING: u8 = 2;
const CRITICAL: u8 = 3;

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Change {
    owner: Id,
    token: u64,
    action: u8,
}

#[derive(Default)]
struct Frame {
    owner: Id,
    token: u64,
    drawn: f64,
    bytes: usize,
    loose: bool,
    reduced: bool,
    reducing: bool,
    showing: bool,
    reading: bool,
    // The deadline follows the surface token through a history transfer.
    // Removing a frame also removes its deferred residency request.
    hidden_until: Option<f64>,
    // A confirmed kernel transition, independent of intended residency.
    resident: Option<bool>,
}

impl Frame {
    fn change(&self, action: u8) -> Change {
        Change {
            owner: self.owner,
            token: self.token,
            action,
        }
    }

    fn cost(&self, reduce: bool) -> u128 {
        if self.reducing || reduce {
            (self.bytes / 4) as u128
        } else {
            self.bytes as u128
        }
    }
}

#[derive(Default)]
pub struct Frames {
    // Small, bounded by the surface byte budget. Most recent first.
    row: Vec<Frame>,
    near: Vec<Id>,
    pending: HashMap<Id, (u64, f64)>,
    next: u64,
    windows: Vec<usize>,
    fit_queued: bool,
    wake_queued: bool,
}

#[repr(C)]
#[derive(Default, Debug, PartialEq)]
pub struct Wake {
    wait: f64,
    firm: bool,
}

impl Frames {
    // A turn may contain multiple picks across several windows and a burst
    // of completed thumbnail reads. One final plan covers them all. Retain
    // distinct window keys so a closed last window can fall back to another.
    fn queue(&mut self, window: usize) -> bool {
        let schedule = self.windows.is_empty() && !self.fit_queued;
        if window == 0 {
            self.fit_queued = true;
        } else if self.windows.last() != Some(&window) {
            self.windows.retain(|&key| key != window);
            self.windows.push(window);
        }
        schedule
    }

    fn drain(&mut self, out: &mut [usize]) -> usize {
        let count = self.windows.len() + usize::from(self.fit_queued);
        if out.len() < count {
            return usize::MAX;
        }
        for (slot, key) in out.iter_mut().zip(self.windows.drain(..).rev()) {
            *slot = key;
        }
        if self.fit_queued {
            out[count - 1] = 0;
            self.fit_queued = false;
        }
        count
    }

    fn hidden(&mut self, token: u64, reading: bool, now: f64) -> f64 {
        let Some(frame) = self.row.iter_mut().find(|f| f.token == token) else {
            return 0.;
        };
        frame.showing = false;
        frame.reading = reading;
        frame.hidden_until = Some(now + 0.25);
        if self.wake_queued {
            return 0.;
        }
        self.wake_queued = true;
        0.25
    }

    fn wake(&mut self, now: f64) -> Wake {
        let mut next = f64::INFINITY;
        for frame in &mut self.row {
            let Some(due) = frame.hidden_until else {
                continue;
            };
            if frame.showing || frame.reading || frame.reducing {
                // The final reader or reduction completion asks for a fit.
                frame.hidden_until = None;
            } else {
                next = next.min(due);
            }
        }
        if next.is_finite() && next > now {
            // The earliest surface was replaced or shown again.
            return Wake {
                wait: next - now,
                firm: false,
            };
        }
        self.wake_queued = false;
        if !next.is_finite() {
            return Wake::default();
        }
        // A firm pass already examines every idle surface. Later callbacks
        // for the same burst would only repeat that work.
        for frame in &mut self.row {
            frame.hidden_until = None;
        }
        Wake {
            wait: 0.,
            firm: true,
        }
    }

    fn token(&mut self) -> u64 {
        self.next = self.next.wrapping_add(1).max(1);
        self.next
    }

    fn begin(&mut self, id: Id, now: f64, reuse: f64, matches: bool) -> u64 {
        if self
            .pending
            .get(&id)
            .is_some_and(|&(_, start)| now - start < 4.0)
        {
            return 0;
        }
        if matches
            && self
                .row
                .iter()
                .any(|frame| frame.owner == id && now - frame.drawn < reuse)
        {
            return 0;
        }
        let token = self.token();
        self.pending.insert(id, (token, now));
        token
    }

    fn reply(&mut self, id: Id, token: u64, finish: bool) -> bool {
        if self.pending.get(&id).map(|p| p.0) != Some(token) {
            return false;
        }
        if finish {
            self.pending.remove(&id);
        }
        true
    }

    fn remove(&mut self, id: Id, cancel: bool) {
        if cancel {
            self.pending.remove(&id);
        }
        self.row.retain(|frame| frame.owner != id);
    }

    fn store(&mut self, id: Id, bytes: usize, drawn: f64, reduced: bool) -> u64 {
        self.remove(id, true);
        let token = self.token();
        self.row.insert(
            0,
            Frame {
                owner: id,
                token,
                bytes,
                drawn,
                reduced,
                ..Frame::default()
            },
        );
        token
    }

    fn promote(&mut self, token: u64) -> bool {
        let Some(index) = self.row.iter().position(|f| f.token == token) else {
            return false;
        };
        self.row[..=index].rotate_right(1);
        true
    }

    fn rehome(&mut self, token: u64, to: Id, now: f64, loose: bool) -> bool {
        if !self.promote(token) {
            return false;
        }
        let previous = self.row[0].owner;
        self.pending.remove(&previous);
        self.pending.remove(&to);
        if previous != to {
            self.row.retain(|frame| frame.owner != to);
        }
        let frame = &mut self.row[0];
        frame.owner = to;
        frame.drawn = now;
        frame.loose = loose;
        true
    }

    fn finish_reduction(&mut self, token: u64, bytes: usize) -> bool {
        let Some(frame) = self.row.iter_mut().find(|f| f.token == token && f.reducing) else {
            return false;
        };
        frame.reducing = false;
        if bytes == 0 || frame.showing || frame.reading {
            return false;
        }
        frame.reduced = true;
        frame.bytes = bytes;
        frame.resident = None;
        true
    }

    fn plan(
        &mut self,
        mode: u8,
        budget: usize,
        whole: usize,
        minimum: usize,
        out: &mut [Change],
    ) -> usize {
        if out.len() < self.row.len() {
            return usize::MAX;
        }
        if mode == CRITICAL {
            self.pending.clear();
        }
        let mut count = 0;
        if mode >= WARNING {
            let mut index = 0;
            self.row.retain(|f| {
                let keep = f.showing || (mode == WARNING && index < 2);
                index += 1;
                if !keep {
                    out[count] = f.change(DROP);
                    count += 1;
                }
                keep
            });
        }
        if mode != FIRM {
            // Decide reductions and evictions in the same recency order.
            // A pending reduction already reserves its projected cost.
            let start = count;
            let mut bytes = 0u128;
            for (index, frame) in self.row.iter().enumerate() {
                let shrink = index >= whole
                    && !frame.reduced
                    && !frame.reducing
                    && !frame.showing
                    && !frame.reading
                    && !self.near.contains(&frame.owner);
                bytes += frame.cost(shrink);
                out[start + index] = frame.change(if shrink { REDUCE } else { 0 });
            }
            for (frame, change) in self.row.iter().zip(&mut out[start..]).rev() {
                if bytes <= budget as u128 {
                    break;
                }
                if !frame.showing {
                    bytes -= frame.cost(change.action == REDUCE);
                    change.action = DROP;
                }
            }
            // Compact in place. The write position never overtakes the read.
            let mut pos = start;
            self.row.retain_mut(|frame| {
                let action = out[pos];
                pos += 1;
                if action.action != 0 {
                    out[count] = action;
                    count += 1;
                    if action.action == DROP {
                        return false;
                    }
                    frame.reducing = true;
                }
                true
            });
        }
        let mut held = 0usize;
        for (rank, frame) in self.row.iter().enumerate() {
            if frame.showing || frame.reading || frame.reducing {
                continue;
            }
            let hold = rank < minimum || held.saturating_add(frame.bytes) <= budget / 2;
            if hold {
                held = held.saturating_add(frame.bytes);
            }
            if frame.resident != Some(hold) {
                out[count] = frame.change(if hold { HOLD } else { LOOSEN });
                count += 1;
            }
        }
        count
    }
}

#[no_mangle]
pub extern "C" fn phantom_frames_new() -> *mut Frames {
    Box::into_raw(Box::default())
}

/// # Safety
/// Free a live cache exactly once after its last use.
#[no_mangle]
pub unsafe extern "C" fn phantom_frames_free(cache: *mut Frames) {
    if !cache.is_null() {
        drop(unsafe { Box::from_raw(cache) });
    }
}

/// # Safety
/// Exclusive live cache.
#[no_mangle]
pub unsafe extern "C" fn phantom_frames_begin(
    cache: *mut Frames,
    id: IdValue,
    now: f64,
    reuse: f64,
    matches: bool,
) -> u64 {
    unsafe { &mut *cache }.begin(id.bytes, now, reuse, matches)
}

/// # Safety
/// Exclusive live cache.
#[no_mangle]
pub unsafe extern "C" fn phantom_frames_reply(
    cache: *mut Frames,
    id: IdValue,
    token: u64,
    finish: bool,
) -> bool {
    unsafe { &mut *cache }.reply(id.bytes, token, finish)
}

/// # Safety
/// Exclusive live cache.
#[no_mangle]
pub unsafe extern "C" fn phantom_frames_store(
    cache: *mut Frames,
    id: IdValue,
    bytes: usize,
    drawn: f64,
    reduced: bool,
) -> u64 {
    unsafe { &mut *cache }.store(id.bytes, bytes, drawn, reduced)
}

/// # Safety
/// Exclusive live cache.
#[no_mangle]
pub unsafe extern "C" fn phantom_frames_move(
    cache: *mut Frames,
    token: u64,
    to: IdValue,
    now: f64,
    loose: bool,
) -> bool {
    unsafe { &mut *cache }.rehome(token, to.bytes, now, loose)
}

/// # Safety
/// Live cache for this read.
#[no_mangle]
pub unsafe extern "C" fn phantom_frames_loose(cache: *const Frames, token: u64) -> bool {
    unsafe { &*cache }
        .row
        .iter()
        .any(|f| f.token == token && f.loose)
}

/// # Safety
/// Exclusive live cache.
#[no_mangle]
pub unsafe extern "C" fn phantom_frames_remove(cache: *mut Frames, id: IdValue, cancel: bool) {
    unsafe { &mut *cache }.remove(id.bytes, cancel);
}

/// # Safety
/// Exclusive live cache.
#[no_mangle]
pub unsafe extern "C" fn phantom_frames_clear(cache: *mut Frames) {
    let cache = unsafe { &mut *cache };
    cache.row.clear();
    cache.pending.clear();
}

/// # Safety
/// Exclusive live cache and count readable IDs disjoint from it.
#[no_mangle]
pub unsafe extern "C" fn phantom_frames_near(cache: *mut Frames, ids: *const Id, count: usize) {
    let cache = unsafe { &mut *cache };
    cache.near.clear();
    cache.near.extend_from_slice(unsafe { read(ids, count) });
}

/// # Safety
/// Exclusive live cache.
#[no_mangle]
pub unsafe extern "C" fn phantom_frames_touch(cache: *mut Frames, token: u64) {
    unsafe { &mut *cache }.promote(token);
}

/// # Safety
/// Exclusive live cache.
#[no_mangle]
pub unsafe extern "C" fn phantom_frames_busy(
    cache: *mut Frames,
    token: u64,
    showing: bool,
    reading: bool,
) {
    if let Some(frame) = unsafe { &mut *cache }
        .row
        .iter_mut()
        .find(|f| f.token == token)
    {
        frame.showing = showing;
        frame.reading = reading;
        if showing {
            frame.hidden_until = None;
        }
    }
}

/// # Safety
/// Exclusive live cache. Window keys are opaque and never dereferenced.
#[no_mangle]
pub unsafe extern "C" fn phantom_frames_queue(cache: *mut Frames, window: usize) -> bool {
    unsafe { (&mut *cache).queue(window) }
}

/// # Safety
/// Exclusive live cache and capacity disjoint initialized output slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_frames_drain(
    cache: *mut Frames,
    windows: *mut usize,
    capacity: usize,
) -> usize {
    unsafe { (&mut *cache).drain(write(windows, capacity)) }
}

/// # Safety
/// Exclusive live cache. Only call when the final display detaches.
#[no_mangle]
pub unsafe extern "C" fn phantom_frames_hidden(
    cache: *mut Frames,
    token: u64,
    reading: bool,
    now: f64,
) -> f64 {
    unsafe { (&mut *cache).hidden(token, reading, now) }
}

/// # Safety
/// Exclusive live cache on the scheduled wake.
#[no_mangle]
pub unsafe extern "C" fn phantom_frames_wake(cache: *mut Frames, now: f64) -> Wake {
    unsafe { (&mut *cache).wake(now) }
}

/// # Safety
/// Exclusive live cache.
#[no_mangle]
pub unsafe extern "C" fn phantom_frames_resident(cache: *mut Frames, token: u64, held: bool) {
    if let Some(frame) = unsafe { &mut *cache }
        .row
        .iter_mut()
        .find(|f| f.token == token)
    {
        frame.resident = Some(held);
    }
}

/// # Safety
/// Exclusive live cache.
#[no_mangle]
pub unsafe extern "C" fn phantom_frames_reduced(
    cache: *mut Frames,
    token: u64,
    bytes: usize,
) -> bool {
    unsafe { &mut *cache }.finish_reduction(token, bytes)
}

/// # Safety
/// Exclusive live cache and capacity initialized writable changes, disjoint from it.
#[no_mangle]
pub unsafe extern "C" fn phantom_frames_plan(
    cache: *mut Frames,
    mode: u8,
    budget: usize,
    whole: usize,
    kept: usize,
    out: *mut Change,
    capacity: usize,
) -> usize {
    unsafe { (&mut *cache).plan(mode, budget, whole, kept, write(out, capacity)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{previews, Preview};
    use std::collections::{HashMap, HashSet};

    const FIT: u8 = 1;

    fn id(i: usize) -> Id {
        (i as u128).to_le_bytes()
    }

    #[test]
    fn switching_and_thumbnail_work_share_one_turn() {
        let mut cache = Frames::default();
        assert!(cache.queue(1));
        for i in 0..100 {
            assert!(!cache.queue(i % 3));
        }
        assert!(!cache.queue(1));
        assert_eq!(cache.drain(&mut [0; 2]), usize::MAX);
        let mut slots = [0; 3];
        assert_eq!(cache.drain(&mut slots), 3);
        assert_eq!(slots, [1, 2, 0]);
        assert_eq!(cache.drain(&mut slots), 0);
        assert!(cache.queue(0));
        assert!(!cache.queue(0));
        assert_eq!(cache.drain(&mut slots), 1);
        assert_eq!(slots[0], 0);
    }

    #[test]
    fn a_retired_or_visible_surface_cannot_trigger_an_early_pass() {
        let mut cache = Frames::default();
        let first = cache.store(id(1), 100, 0., false);
        let second = cache.store(id(2), 100, 0., false);
        let third = cache.store(id(3), 100, 0., false);
        assert_eq!(cache.hidden(first, false, 1.), 0.25);
        assert_eq!(cache.hidden(second, false, 1.0625), 0.);
        assert_eq!(cache.hidden(third, false, 1.125), 0.);
        cache.remove(id(1), true);
        unsafe { phantom_frames_busy(&mut cache, second, true, false) };
        assert_eq!(
            cache.wake(1.25),
            Wake {
                wait: 0.125,
                firm: false
            }
        );
        assert!(cache.rehome(third, id(4), 1.3, true));
        assert!(cache.wake(1.375).firm);
        assert_eq!(cache.wake(2.), Wake::default());
        assert_eq!(cache.hidden(first, false, 2.), 0.);
        assert_eq!(cache.hidden(third, true, 2.), 0.25);
        assert_eq!(cache.wake(2.25), Wake::default());
    }

    #[test]
    fn match_checks_viewport_and_address_without_exposing_the_url() {
        let a = Viewport {
            width: 800.0,
            height: 600.0,
            scale: 2.0,
            zoom: 1.0,
            magnification: 1.0,
            scroll: 123.0,
            dark: false,
        };
        let check = |b, same, loose| phantom_frame_match(a, b, same, loose);
        assert_eq!(check(a, true, false), 0);
        assert_eq!(check(a, false, false), 1);
        assert_eq!(
            check(
                Viewport {
                    width: 800.5,
                    scroll: 124.0,
                    ..a
                },
                true,
                false
            ),
            0
        );
        assert_eq!(
            check(
                Viewport {
                    height: 599.49,
                    ..a
                },
                true,
                true
            ),
            2
        );
        assert_eq!(
            check(
                Viewport {
                    width: f64::NAN,
                    ..a
                },
                true,
                false
            ),
            2
        );
        assert_eq!(check(Viewport { scale: 1.0, ..a }, true, true), 3);
        assert_eq!(check(Viewport { zoom: 1.002, ..a }, true, false), 4);
        assert_eq!(
            check(
                Viewport {
                    magnification: 1.002,
                    ..a
                },
                true,
                false
            ),
            4
        );
        assert_eq!(check(Viewport { dark: true, ..a }, false, true), 5);
        assert_eq!(check(Viewport { scroll: 124.1, ..a }, true, false), 6);
        assert_eq!(
            check(
                Viewport {
                    scroll: f64::INFINITY,
                    ..a
                },
                true,
                false
            ),
            6
        );
        assert_eq!(
            check(
                Viewport {
                    zoom: 2.0,
                    scroll: 0.0,
                    ..a
                },
                false,
                true
            ),
            0
        );
    }

    #[test]
    fn older_callbacks_never_consume_a_replacement_or_resurrect_a_closed_page() {
        let mut f = Frames::default();
        let first = f.begin(id(1), 0.0, 2.0, false);
        assert!(f.reply(id(1), first, false));
        assert_eq!(f.begin(id(1), 3.99, 2.0, false), 0);
        let second = f.begin(id(1), 4.0, 2.0, false);
        assert_ne!(first, second);
        assert!(!f.reply(id(1), first, true));
        assert!(f.reply(id(1), second, true));
        assert!(!f.reply(id(1), second, true));
        let surface = f.store(id(1), 100, 5.0, false);
        assert_eq!(f.begin(id(1), 6.99, 2.0, true), 0);
        assert_eq!(f.begin(id(1), 34.99, 30.0, true), 0);
        let next = f.begin(id(1), 35.0, 30.0, true);
        let pending = f.begin(id(2), 35.0, 2.0, false);
        assert!(f.rehome(surface, id(2), 35.0, true));
        assert!(f.row[0].loose);
        assert!(!f.reply(id(1), next, true));
        assert!(!f.reply(id(2), pending, true));
        let capture = f.begin(id(2), 35.1, 2.0, false);
        assert_ne!(capture, 0);
        f.remove(id(2), false);
        assert!(f.reply(id(2), capture, false));
        f.remove(id(2), true);
        assert!(!f.reply(id(2), capture, true));
        let new = f.store(id(2), 80, 36.0, true);
        assert_ne!(surface, new);
        assert!(!f.row[0].loose);
        assert!(!f.rehome(surface, id(3), 37.0, true));
        assert_eq!(f.row[0].owner, id(2));
    }

    #[test]
    fn decisions_match_two_pass_snapshot_and_only_confirmed_changes_are_skipped() {
        let mut out = [Change::default(); 128];
        for seed in 0..1024 {
            let n = (seed * 17) % 81;
            let budget = (seed * 19) % 400;
            let whole = seed % 6;
            let minimum = seed % 4;
            let mut f = Frames::default();
            let mut rows = Vec::new();
            for slot in 0..n {
                let flags = slot * 73 + seed * 11;
                let row = Preview {
                    used: slot as f64,
                    bytes: flags % 22 + 1,
                    slot,
                    reduced: flags % 3 == 0,
                    near: flags % 8 == 1,
                    showing: flags % 13 == 3,
                    ..Preview::default()
                };
                f.store(id(slot), row.bytes, row.used, row.reduced);
                if row.near {
                    f.near.push(id(slot));
                }
                f.row[0].showing = row.showing;
                rows.push(row);
            }
            previews(&mut rows, budget, whole);
            let mut expected = HashMap::new();
            let mut held = 0;
            let mut rank = 0;
            for row in &rows {
                let action = if row.drop {
                    DROP
                } else if row.halve {
                    REDUCE
                } else if row.showing {
                    0
                } else if rank < minimum || held + row.bytes <= budget / 2 {
                    held += row.bytes;
                    HOLD
                } else {
                    LOOSEN
                };
                if !row.drop {
                    rank += 1;
                }
                if action != 0 {
                    expected.insert(id(row.slot), action);
                }
            }
            let count = f.plan(FIT, budget, whole, minimum, &mut out);
            let actual: HashMap<_, _> = out[..count].iter().map(|c| (c.owner, c.action)).collect();
            assert_eq!(count, actual.len());
            assert_eq!(actual, expected);
            let expected_owners: Vec<_> = rows
                .iter()
                .filter(|r| !r.drop)
                .map(|r| id(r.slot))
                .collect();
            assert_eq!(
                f.row.iter().map(|r| r.owner).collect::<Vec<_>>(),
                expected_owners
            );

            // A failed transition must be offered again. An asynchronous
            // reduction remains reserved and must not be offered twice.
            let again = f.plan(FIT, budget, whole, minimum, &mut out);
            assert_eq!(
                again,
                expected
                    .values()
                    .filter(|&&v| v == HOLD || v == LOOSEN)
                    .count()
            );
            for change in &out[..again] {
                assert_eq!(Some(&change.action), expected.get(&change.owner));
                unsafe { phantom_frames_resident(&mut f, change.token, change.action == HOLD) };
            }
            assert_eq!(f.plan(FIT, budget, whole, minimum, &mut out), 0);
        }
    }

    #[test]
    fn pressure_keeps_displayed_frames_and_invalidates_only_on_critical() {
        let mut f = Frames::default();
        let mut out = [Change::default(); 8];
        for i in 0..8 {
            f.store(id(i), 32, i as f64, true);
            f.row[0].showing = i == 3;
        }
        let token = f.begin(id(9), 1.0, 2.0, false);
        assert_eq!(f.plan(CRITICAL, 100, 3, 2, &mut out[..7]), usize::MAX);
        assert_eq!(f.row.len(), 8);
        assert!(f.reply(id(9), token, false));
        let n = f.plan(WARNING, 256, 3, 2, &mut out);
        let dropped: HashSet<_> = out[..n]
            .iter()
            .filter(|c| c.action == DROP)
            .map(|c| c.owner)
            .collect();
        assert_eq!(dropped, [0, 1, 2, 4, 5].map(id).into_iter().collect());
        assert_eq!(f.row.len(), 3);
        assert!(f.reply(id(9), token, false));
        assert_eq!(f.plan(CRITICAL, 0, 3, 2, &mut out), 2);
        assert!(!f.reply(id(9), token, false));
        assert_eq!(f.row[0].owner, id(3));
        f.row[0].showing = false;
        assert_eq!(f.plan(CRITICAL, 0, 3, 2, &mut out), 1);
        assert!(f.row.is_empty());
        let late = f.begin(id(4), 3.0, 2.0, false);
        assert_eq!(f.plan(CRITICAL, 0, 3, 2, &mut []), 0);
        assert!(!f.reply(id(4), late, true));
    }

    #[test]
    fn a_reduction_cannot_replace_a_frame_in_use_or_a_newer_capture() {
        let mut f = Frames::default();
        let mut out = [Change::default(); 3];
        let token = f.store(id(1), 100, 1.0, false);
        assert_eq!(f.plan(FIT, 26, 0, 0, &mut out), 1);
        assert_eq!(out[0].action, REDUCE);
        assert_eq!(f.plan(FIT, 26, 0, 0, &mut out), 0);
        assert!(f.rehome(token, id(2), 2.0, false));
        f.row[0].reading = true;
        assert!(!f.finish_reduction(token, 24));
        assert_eq!(f.plan(FIT, 100, 0, 0, &mut out), 0);
        f.row[0].reading = false;
        f.plan(FIT, 26, 0, 0, &mut out);
        f.row[0].showing = true;
        assert!(!f.finish_reduction(token, 25));
        assert_eq!(f.row[0].bytes, 100);
        f.row[0].showing = false;
        f.plan(FIT, 26, 0, 0, &mut out);
        assert!(!f.finish_reduction(token, 0));
        assert!(!f.row[0].reducing);
        f.plan(FIT, 26, 0, 0, &mut out);
        let next = f.store(id(2), 80, 3.0, false);
        assert!(!f.finish_reduction(token, 25));
        f.plan(FIT, 20, 0, 0, &mut out);
        assert!(f.finish_reduction(next, 22));
        assert_eq!(f.plan(FIT, 20, 0, 0, &mut out), 1);
        assert_eq!(out[0].action, DROP);
        assert!(f.row.is_empty());
    }
}
