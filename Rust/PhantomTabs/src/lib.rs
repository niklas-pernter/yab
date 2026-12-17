//! Persistent browser state and policy. The host owns UI objects and input buffers.
mod activation;
mod agent_activity;
mod agent_cleanup;
mod arena;
mod browser;
mod cell_ordinals;
mod cell_text;
mod cells;
mod checkpoint;
mod column;
mod delivery;
mod downloads;
mod drag;
mod erase;
mod extension_groups;
mod extensions;
mod field;
mod filing;
mod filters;
mod folder_refresh;
mod folder_slots;
mod folders;
mod frames;
mod grid;
mod grouping;
mod handoff;
mod icons;
mod idle_sweep;
mod kept;
mod link_routes;
mod media_polls;
mod motion;
mod navigation;
mod offers;
mod output;
mod page_activation;
mod page_recovery;
mod page_updates;
mod paging;
mod parked_pages;
mod parking;
mod parser;
mod pin_grid;
mod pins;
mod player;
mod processes;
mod query_walk;
mod reconcile;
mod recovery;
mod reflow;
mod rendition;
mod reopen;
mod restore_rows;
mod row_shape;
mod rows;
mod runtime;
mod save_queue;
mod saved_field;
mod scheduler;
mod screen;
mod script_sites;
mod scroll;
mod search;
mod services;
#[cfg(target_os = "macos")]
mod shell;
mod skip;
mod snapshot_scroll;
mod splits;
mod stage;
mod status;
mod storage;
mod stream;
mod strip;
mod stuck;
mod styled;
mod styled_row;
mod suspension;
mod switch_walk;
mod target_search;
mod terminal_display;
mod terminals;
mod tidy;
mod transitions;
mod tune;
mod undo;
mod vt;
mod watch_updates;
mod workspace;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::slice;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Pair {
    first: [u8; 16],
    second: [u8; 16],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Tab {
    id: [u8; 16],
    touched: f64,
    slot: usize,
    active: bool,
    agent: bool,
    retained: bool,
    asleep: bool,
}

// Use the original slot as the tie breaker so equal timestamps retain row order.
fn newest(a: &Tab, b: &Tab) -> Ordering {
    b.active
        .cmp(&a.active)
        .then_with(|| b.touched.total_cmp(&a.touched))
        .then_with(|| a.slot.cmp(&b.slot))
}

fn compact<T: Copy>(items: &mut [T], mut keep: impl FnMut(&T) -> bool) -> &mut [T] {
    let mut out = 0;
    for i in 0..items.len() {
        if keep(&items[i]) {
            items[out] = items[i];
            out += 1;
        }
    }
    &mut items[..out]
}

fn switch_order(tabs: &mut [Tab], pairs: &[Pair], limit: usize) -> usize {
    if limit == 0 {
        return 0;
    }
    let tabs = compact(tabs, |t| {
        (t.active || !t.agent) && !(t.retained && t.asleep)
    });
    // The share picker generally needs just five rows. Split pairs must
    // collapse before truncation, since either half may win.
    if pairs.is_empty() && limit < tabs.len() {
        tabs.select_nth_unstable_by(limit, newest);
        tabs[..limit].sort_unstable_by(newest);
        return limit;
    }
    tabs.sort_unstable_by(newest);
    if pairs.is_empty() {
        return tabs.len();
    }
    let mut group = HashMap::with_capacity(pairs.len() * 2);
    for pair in pairs {
        group.entry(pair.first).or_insert(pair.first);
        group.entry(pair.second).or_insert(pair.first);
    }
    let mut taken = HashSet::with_capacity(pairs.len());
    compact(tabs, |tab| match group.get(&tab.id) {
        Some(&id) => taken.insert(id),
        None => true,
    })
    .len()
    .min(limit)
}

fn back(tabs: &[Tab], live_only: bool) -> Option<usize> {
    tabs.iter()
        .filter(|t| !t.agent && !(t.asleep && (live_only || t.retained)))
        .min_by(|a, b| b.touched.total_cmp(&a.touched).then(a.slot.cmp(&b.slot)))
        .map(|tab| tab.slot)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Sleeper {
    idle: f64,
    bytes: u64,
    slot: usize,
    recent: usize,
    revisited: bool,
    last_resort: bool,
}

fn idle_order(tabs: &mut [Sleeper], wait: f64) -> usize {
    let ready = compact(tabs, |t| {
        t.idle >= wait && !t.revisited && t.recent == 0 && !t.last_resort
    });
    ready.sort_unstable_by(|a, b| b.idle.total_cmp(&a.idle).then(a.slot.cmp(&b.slot)));
    ready.len()
}

impl Sleeper {
    fn tier(&self) -> u8 {
        if self.recent != 0 {
            3
        } else if self.last_resort {
            2
        } else if self.revisited {
            1
        } else {
            0
        }
    }
}

// Candidates have already passed the browser's live sleep checks. During
// critical pressure release just one, then let macOS reassess memory.
fn relief(tabs: &[Sleeper]) -> Option<usize> {
    relief_winner(tabs).map(|tab| tab.slot)
}

fn relief_winner(tabs: &[Sleeper]) -> Option<&Sleeper> {
    tabs.iter().min_by(|a, b| {
        a.tier()
            .cmp(&b.tier())
            .then_with(|| {
                if a.recent != 0 {
                    b.recent.cmp(&a.recent)
                } else {
                    b.bytes
                        .cmp(&a.bytes)
                        .then_with(|| b.idle.total_cmp(&a.idle))
                }
            })
            .then(a.slot.cmp(&b.slot))
    })
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Preview {
    used: f64,
    bytes: usize,
    slot: usize,
    reduced: bool,
    near: bool,
    showing: bool,
    halve: bool,
    drop: bool,
}

impl Preview {
    fn planned_bytes(&self) -> u128 {
        (if self.halve {
            self.bytes / 4
        } else {
            self.bytes
        }) as u128
    }
}

fn previews(frames: &mut [Preview], budget: usize, whole: usize) {
    frames.sort_unstable_by(|a, b| b.used.total_cmp(&a.used).then(a.slot.cmp(&b.slot)));
    let mut total = 0_u128;
    for (i, f) in frames.iter_mut().enumerate() {
        f.drop = false;
        f.halve = i >= whole && !f.near && !f.showing && !f.reduced;
        total += f.planned_bytes();
    }
    for f in frames.iter_mut().rev() {
        if total <= budget as u128 {
            break;
        }
        if !f.showing {
            total -= f.planned_bytes();
            f.drop = true;
            f.halve = false;
        }
    }
}

// Swift may pass a null base for an empty array. A nonempty buffer must
// be initialized, aligned, and live for the call. Mutable slices are exclusive.
unsafe fn read<'a, T>(ptr: *const T, n: usize) -> &'a [T] {
    if n == 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(ptr, n) }
    }
}

unsafe fn write<'a, T>(ptr: *mut T, n: usize) -> &'a mut [T] {
    if n == 0 {
        &mut []
    } else {
        unsafe { slice::from_raw_parts_mut(ptr, n) }
    }
}

/// # Safety
/// Pass disjoint buffers of count writable tabs and npairs readable pairs.
#[no_mangle]
pub unsafe extern "C" fn phantom_switch(
    tabs: *mut Tab,
    count: usize,
    pairs: *const Pair,
    npairs: usize,
    limit: usize,
) -> usize {
    switch_order(
        unsafe { write(tabs, count) },
        unsafe { read(pairs, npairs) },
        limit,
    )
}

/// # Safety
/// Pass count readable tabs.
#[no_mangle]
pub unsafe extern "C" fn phantom_back(tabs: *const Tab, count: usize, live_only: bool) -> usize {
    back(unsafe { read(tabs, count) }, live_only).unwrap_or(count)
}

/// # Safety
/// Pass count writable tab records.
#[no_mangle]
pub unsafe extern "C" fn phantom_idle(tabs: *mut Sleeper, count: usize, wait: f64) -> usize {
    idle_order(unsafe { write(tabs, count) }, wait)
}

/// # Safety
/// Pass count readable tab records.
#[no_mangle]
pub unsafe extern "C" fn phantom_relief(tabs: *const Sleeper, count: usize) -> usize {
    relief(unsafe { read(tabs, count) }).unwrap_or(count)
}

/// # Safety
/// Pass count writable preview records.
#[no_mangle]
pub unsafe extern "C" fn phantom_previews(
    frames: *mut Preview,
    count: usize,
    budget: usize,
    whole: usize,
) {
    previews(unsafe { write(frames, count) }, budget, whole)
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Location {
    id: [u8; 16],
    slot: usize,
}

/// # Safety
/// Pass count writable entries. The caller invalidates the index on row changes.
#[no_mangle]
pub unsafe extern "C" fn phantom_index(row: *mut Location, count: usize) {
    let slots = unsafe { write(row, count) };
    slots.sort_unstable_by(|a, b| a.id.cmp(&b.id).then(a.slot.cmp(&b.slot)));
}

/// # Safety
/// Pass count indexed entries and a pointer to one initialized ID.
#[no_mangle]
pub unsafe extern "C" fn phantom_lookup(
    row: *const Location,
    count: usize,
    id: *const [u8; 16],
) -> usize {
    let slots = unsafe { read(row, count) };
    let key = unsafe { *id };
    let at = slots.partition_point(|s| s.id < key);
    slots
        .get(at)
        .filter(|s| s.id == key)
        .map_or(count, |s| s.slot)
}

/// # Safety
/// Pass count initialized booleans. Returns count when no other tab is reachable.
#[no_mangle]
pub unsafe extern "C" fn phantom_step(
    skip: *const bool,
    count: usize,
    from: usize,
    direction: isize,
) -> usize {
    if from >= count || direction == 0 {
        return count;
    }
    let skip = unsafe { read(skip, count) };
    let mut at = from;
    for _ in 1..count {
        at = if direction > 0 {
            (at + 1) % count
        } else if at == 0 {
            count - 1
        } else {
            at - 1
        };
        if !skip[at] {
            return at;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(slot: usize, touched: f64) -> Tab {
        Tab {
            id: [slot as u8; 16],
            touched,
            slot,
            ..Tab::default()
        }
    }

    #[test]
    fn active_wins_a_split_and_ineligible_rows_stay_out() {
        let mut rows = [
            tab(0, 10.),
            tab(1, 2.),
            tab(2, 12.),
            tab(3, 13.),
            tab(4, 2.),
        ];
        rows[1].active = true;
        rows[1].agent = true;
        rows[2].retained = true;
        rows[2].asleep = true;
        rows[3].agent = true;
        rows[4].asleep = true;
        let pair = Pair {
            first: rows[0].id,
            second: rows[1].id,
        };
        let count = switch_order(&mut rows, &[pair], usize::MAX);
        assert_eq!(count, 2);
        assert_eq!([rows[0].slot, rows[1].slot], [1, 4]);
    }

    #[test]
    fn limited_lists_match_a_stable_full_walk_including_ties() {
        let input: Vec<_> = (0..173).map(|i| tab(i, ((i * 79) % 19) as f64)).collect();
        let mut expected = input.clone();
        expected.sort_by(|a, b| b.touched.total_cmp(&a.touched));
        for limit in 0..=input.len() + 1 {
            let mut rows = input.clone();
            let n = switch_order(&mut rows, &[], limit);
            assert_eq!(n, limit.min(input.len()));
            for (a, b) in rows[..n].iter().zip(&expected) {
                assert_eq!(a.slot, b.slot);
            }
        }
    }

    #[test]
    fn closing_skips_agent_and_sleeping_kept_tabs() {
        let mut rows = [tab(0, 1.), tab(1, 1.), tab(2, 2.), tab(3, 3.), tab(4, 4.)];
        rows[4].agent = true;
        rows[3].retained = true;
        rows[3].asleep = true;
        rows[2].asleep = true;
        assert_eq!(back(&rows, false), Some(2));
        assert_eq!(back(&rows, true), Some(0));
        assert_eq!(back(&rows[2..], true), None);
    }

    #[test]
    fn timer_preserves_recent_and_frequent_tabs() {
        let mut rows: Vec<_> = (0..7)
            .map(|slot| Sleeper {
                slot,
                idle: slot as f64,
                ..Sleeper::default()
            })
            .collect();
        rows[6].recent = 2;
        rows[5].revisited = true;
        rows[4].last_resort = true;
        let n = idle_order(&mut rows, 2.);
        assert_eq!(n, 2);
        assert_eq!([rows[0].slot, rows[1].slot], [3, 2]);
    }

    #[test]
    fn critical_pressure_honors_tiers_weight_idle_and_recent_order() {
        let mut rows: Vec<_> = (0..7)
            .map(|slot| Sleeper {
                slot,
                idle: (7 - slot) as f64,
                bytes: slot as u64 + 1,
                ..Sleeper::default()
            })
            .collect();
        rows[1].bytes = 3;
        rows[3].revisited = true;
        rows[4].last_resort = true;
        rows[5].recent = 2;
        rows[6].recent = 1;
        for slot in [1, 2, 0, 3, 4, 5, 6] {
            assert_eq!(relief(&rows), Some(slot));
            rows.retain(|t| t.slot != slot);
        }
        assert_eq!(relief(&rows), None);
    }

    #[test]
    fn no_visible_preview_is_lost_even_when_it_exceeds_budget() {
        let mut rows = [
            Preview {
                slot: 0,
                bytes: usize::MAX,
                showing: true,
                ..Preview::default()
            },
            Preview {
                slot: 1,
                bytes: 64,
                used: 2.,
                ..Preview::default()
            },
        ];
        previews(&mut rows, 10, 0);
        assert!(rows[0].drop && !rows[0].halve);
        assert!(!rows[1].drop && !rows[1].halve);
    }

    #[test]
    fn index_finds_original_first_slot_and_reports_missing() {
        let mut slots = [
            Location {
                id: [2; 16],
                slot: 0,
            },
            Location {
                id: [1; 16],
                slot: 1,
            },
            Location {
                id: [2; 16],
                slot: 2,
            },
        ];
        unsafe {
            phantom_index(slots.as_mut_ptr(), 3);
            assert_eq!(phantom_lookup(slots.as_ptr(), 3, &[2; 16]), 0);
            assert_eq!(phantom_lookup(slots.as_ptr(), 3, &[1; 16]), 1);
            assert_eq!(phantom_lookup(slots.as_ptr(), 3, &[3; 16]), 3);
        }
    }

    #[test]
    fn stepping_wraps_without_landing_on_closed_folders() {
        let skip = [false, true, false, true];
        unsafe {
            assert_eq!(phantom_step(skip.as_ptr(), 4, 0, -1), 2);
            assert_eq!(phantom_step(skip.as_ptr(), 4, 2, 1), 0);
            assert_eq!(phantom_step(skip.as_ptr(), 2, 0, 1), 2);
        }
    }

    #[test]
    fn empty_swift_arrays_can_have_null_bases() {
        use std::ptr::{null, null_mut};
        unsafe {
            assert_eq!(phantom_switch(null_mut(), 0, null(), 0, 5), 0);
            assert_eq!(phantom_back(null(), 0, false), 0);
            assert_eq!(phantom_idle(null_mut(), 0, 0.), 0);
            assert_eq!(phantom_relief(null(), 0), 0);
            phantom_previews(null_mut(), 0, 0, 0);
            phantom_index(null_mut(), 0);
            assert_eq!(phantom_lookup(null(), 0, &[0; 16]), 0);
            assert_eq!(phantom_step(null(), 0, 0, 1), 0);
        }
    }
}
