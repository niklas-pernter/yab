//! Policies shared by the main-actor window and background services.
use super::{read, write};
use std::collections::{HashMap, HashSet};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Surface {
    used: f64,
    bytes: usize,
    slot: usize,
    busy: bool,
    hold: bool,
}

// Busy surfaces keep their original rank but do not count against the
// volatile-store budget. Swift performs the actual IOSurface transitions.
fn residency(rows: &mut [Surface], minimum: usize, budget: usize) {
    rows.sort_unstable_by(|a, b| b.used.total_cmp(&a.used).then(a.slot.cmp(&b.slot)));
    let mut held = 0usize;
    for (rank, row) in rows.iter_mut().enumerate() {
        row.hold = !row.busy && (rank < minimum || held.saturating_add(row.bytes) <= budget);
        if row.hold {
            held = held.saturating_add(row.bytes);
        }
    }
}

/// # Safety
/// Lend count initialized, exclusive surfaces.
#[no_mangle]
pub unsafe extern "C" fn phantom_residency(
    rows: *mut Surface,
    count: usize,
    minimum: usize,
    budget: usize,
) {
    residency(unsafe { write(rows, count) }, minimum, budget);
}

#[repr(C)]
#[derive(Debug, PartialEq)]
pub struct PressurePlan {
    action: u8,
    reset: bool,
}

#[no_mangle]
pub extern "C" fn phantom_pressure(level: i32, elapsed: f64, expiry: f64) -> PressurePlan {
    let action = match level {
        ..=1 => 0,
        2..=3 => 1,
        _ => 2,
    };
    PressurePlan {
        action,
        reset: action == 0 || (action == 2 && elapsed >= expiry),
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Job {
    pub(super) id: [u8; 16],
    pub(super) slot: usize,
}

// Keep the first eligible occurrence, and never run the same probe twice
// when a tab is temporarily present in both a visible and a parked row.
fn schedule(jobs: &mut [Job], running: &[[u8; 16]]) -> usize {
    let mut seen: HashSet<_> = running.iter().copied().collect();
    super::compact(jobs, |j| seen.insert(j.id)).len()
}

/// # Safety
/// Lend count exclusive jobs and nrunning disjoint IDs.
#[no_mangle]
pub unsafe extern "C" fn phantom_schedule(
    jobs: *mut Job,
    count: usize,
    running: *const [u8; 16],
    nrunning: usize,
) -> usize {
    unsafe { schedule(write(jobs, count), read(running, nrunning)) }
}

// Only relative moves of survivors warrant new position events. Opening or
// closing an unrelated tab must not trigger a notification for the whole row.
pub(super) fn moves(before: &[[u8; 16]], now: &[[u8; 16]], out: &mut [Job]) -> usize {
    let mut slots = HashMap::with_capacity(before.len());
    for &id in before {
        slots.insert(id, None);
    }
    let mut kept = 0;
    for id in now {
        if let Some(slot) = slots.get_mut(id) {
            if slot.is_none() {
                *slot = Some(kept);
            }
            kept += 1;
        }
    }
    let mut moved = 0;
    let mut index = 0;
    for id in before {
        if let Some(Some(pos)) = slots.get(id) {
            if *pos != index {
                out[moved] = Job {
                    id: *id,
                    slot: index,
                };
                moved += 1;
            }
            index += 1;
        }
    }
    moved
}

/// # Safety
/// Pass old_count and new_count IDs and old_count exclusive result slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_moves(
    before: *const [u8; 16],
    old_count: usize,
    now: *const [u8; 16],
    new_count: usize,
    out: *mut Job,
) -> usize {
    unsafe {
        moves(
            read(before, old_count),
            read(now, new_count),
            write(out, old_count),
        )
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TransferStep {
    fraction: f64,
    known: bool,
    started: bool,
}

fn progress(steps: &[TransferStep]) -> f64 {
    let mut total = 0.0;
    let mut count = 0usize;
    let mut started = false;
    for step in steps {
        started |= step.started;
        if step.known {
            total += step.fraction;
            count += 1;
        }
    }
    if count > 0 {
        (total / count as f64 * 200.0).round() / 200.0
    } else if started {
        f64::NAN
    } else {
        0.0
    }
}

/// # Safety
/// Pass count readable transfer steps. NaN denotes indeterminate progress.
#[no_mangle]
pub unsafe extern "C" fn phantom_gauge(steps: *const TransferStep, count: usize) -> f64 {
    progress(unsafe { read(steps, count) })
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Action {
    pub(super) key: usize,
    pub(super) kind: u8,
}

// Count WebKit universal actions independently for each part. Allow rules
// clear both combining maps. Every exception in the repeated tail reserves
// one action, including when a part ends exactly at the line cap.
pub(super) fn partition(
    actions: &[Action],
    room: usize,
    tail: usize,
    cap: usize,
    ends: &mut [usize],
) -> Option<usize> {
    if tail > cap || room == 0 {
        return None;
    }
    let mut combined = HashSet::new();
    let mut used = 0;
    let mut start = 0;
    while start < actions.len() {
        combined.clear();
        let mut cost = tail;
        let mut end = start;
        for a in actions.iter().skip(start).take(room) {
            let add = match a.kind {
                0 => false,
                1 => true,
                2 => {
                    combined.clear();
                    true
                }
                3 => combined.insert(a.key),
                _ => return None,
            };
            if add && cost == cap {
                break;
            }
            cost += usize::from(add);
            end += 1;
        }
        if end == start {
            return None;
        }
        ends[used] = end;
        used += 1;
        start = end;
    }
    Some(used)
}

/// # Safety
/// Pass count action descriptions and count disjoint writable end offsets.
/// Returns count + 1 if no partition can represent these rules.
#[no_mangle]
pub unsafe extern "C" fn phantom_partition(
    actions: *const Action,
    count: usize,
    room: usize,
    tail: usize,
    cap: usize,
    ends: *mut usize,
) -> usize {
    unsafe { partition(read(actions, count), room, tail, cap, write(ends, count)) }
        .unwrap_or(count + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressure_and_surfaces_respect_busy_and_expiry() {
        assert!(phantom_pressure(1, -1.0, 60.0).reset);
        assert!(!phantom_pressure(2, 60.0, 60.0).reset);
        assert!(!phantom_pressure(4, 59.99, 60.0).reset);
        assert!(phantom_pressure(4, 60.0, 60.0).reset);
        let mut rows = [0, 1, 2, 3].map(|i| Surface {
            slot: i,
            used: i as f64,
            busy: i == 3,
            bytes: 3,
            hold: false,
        });
        residency(&mut rows, 2, 5);
        assert_eq!(
            rows.map(|s| (s.slot, s.hold)),
            [(3, false), (2, true), (1, false), (0, false)]
        );
    }

    #[test]
    fn only_survivors_change_relative_position() {
        let old = [1, 2, 3, 4].map(|x| [x; 16]);
        let mut jobs = [Job::default(); 4];
        assert_eq!(moves(&old, &[[8; 16], old[0], old[2]], &mut jobs), 0);
        assert_eq!(moves(&old, &[old[2], [7; 16], old[0]], &mut jobs), 2);
        assert_eq!((jobs[0].id, jobs[0].slot), (old[0], 0));
        assert_eq!((jobs[1].id, jobs[1].slot), (old[2], 1));
        assert_eq!(schedule(&mut jobs[..2], &[old[0]]), 1);
        assert_eq!(jobs[0].id, old[2]);
    }

    #[test]
    fn partitions_cannot_combine_across_an_allow_or_part() {
        let a = |kind| Action { key: 0, kind };
        let body = [a(3), a(3), a(2), a(3), a(1), a(0)];
        let mut ends = [0; 6];
        assert_eq!(partition(&body, 6, 1, 3, &mut ends), Some(2));
        assert_eq!(&ends[..2], &[3, 6]);
        assert_eq!(partition(&body, 2, 1, 3, &mut ends), Some(3));
        assert_eq!(&ends[..3], &[2, 4, 6]);
        assert_eq!(partition(&body, 6, 3, 3, &mut ends), None);
        assert_eq!(partition(&body, 0, 1, 3, &mut ends), None);
    }

    #[test]
    fn transfers_with_no_total_and_completed_transfers() {
        let step = |fraction, known, started| TransferStep {
            fraction,
            known,
            started,
        };
        assert_eq!(progress(&[]), 0.0);
        assert_eq!(progress(&[step(0.0, false, false)]), 0.0);
        assert!(progress(&[step(0.0, false, true)]).is_nan());
        assert_eq!(
            progress(&[step(0.333, true, true), step(0.0, false, true)]),
            0.335
        );
        assert_eq!(progress(&[step(1.0, true, true)]), 1.0);
    }
}
