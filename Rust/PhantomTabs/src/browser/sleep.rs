//! Window-local state for idle sweeps and pressure relief. Timestamps use
//! the awake clock, independent of wall times used for the switcher.
use super::{Browser, Hit, Id, IdWrapper, Rank, Record};
use crate::{compact, read, relief_winner, write, Sleeper};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

#[derive(Default)]
pub(super) struct Index {
    live: BTreeSet<Rank>,
    // Only the current row participates in the opener check. Auxiliary
    // windows and the live sign-in timeout stay with the host.
    children: HashMap<Id, BTreeSet<usize>>,
}

impl Index {
    pub(super) fn insert(&mut self, tab: &Record, parked: bool, offset: usize) {
        if !tab.asleep {
            self.live.insert(Rank {
                touched: tab.awake,
                parked,
                offset,
            });
        }
        if !parked && tab.has_opener {
            self.children.entry(tab.opener).or_default().insert(offset);
        }
    }

    pub(super) fn remove(&mut self, tab: &Record, parked: bool, offset: usize) {
        if !tab.asleep {
            self.live.remove(&Rank {
                touched: tab.awake,
                parked,
                offset,
            });
        }
        if !parked && tab.has_opener {
            if let Some(children) = self.children.get_mut(&tab.opener) {
                children.remove(&offset);
                if children.is_empty() {
                    self.children.remove(&tab.opener);
                }
            }
        }
    }

    pub(super) fn touch(&mut self, tab: &Record, awake: f64, parked: bool, offset: usize) {
        if !tab.asleep {
            Rank::move_clock(&mut self.live, parked, offset, tab.awake, awake);
        }
    }

    pub(super) fn patch(&mut self, old: &Record, new: &Record, parked: bool, offset: usize) {
        if old.asleep != new.asleep
            || (!parked && (old.has_opener != new.has_opener || old.opener != new.opener))
        {
            self.remove(old, parked, offset);
            self.insert(new, parked, offset);
        } else {
            self.touch(old, new.awake, parked, offset);
        }
    }
}

impl Browser {
    fn due(
        &self,
        now: f64,
        wait: f64,
        pressure: bool,
        excluded: &[Id],
        order: &[usize],
        out: &mut [Hit],
    ) -> usize {
        let mut ready = Vec::new();
        // Rank is newest first. Once we pass the deadline, even a very
        // large newer row needs no more work. Compare the actual elapsed
        // interval, preserving rounding at the timer boundary.
        for rank in self.sleep.live.iter().rev() {
            let idle = now - rank.touched;
            if idle < wait {
                break;
            }
            if idle.is_nan() || wait.is_nan() {
                continue;
            }
            let pool = if rank.parked { &self.away } else { &self.front };
            let tab = &pool.records[rank.offset];
            if (!pressure && tab.revisited) || excluded.contains(&tab.id) {
                continue;
            }
            // Parked tabs are indexed in switcher order. Sleep ties use
            // the window's original row order, including shared pins.
            let row = if rank.parked {
                order.get(tab.space).copied().unwrap_or(tab.space)
            } else {
                0
            };
            let hit = Hit {
                id: tab.id,
                space: tab.space,
                slot: tab.slot,
                parked: rank.parked,
            };
            ready.push((idle, row, hit));
        }
        if ready.len() <= out.len() {
            ready.sort_unstable_by(|a, b| {
                let by_row = (a.2.parked, a.1, a.2.slot).cmp(&(b.2.parked, b.1, b.2.slot));
                if pressure {
                    by_row
                } else {
                    b.0.total_cmp(&a.0).then(by_row)
                }
            });
            for (slot, (_, _, hit)) in out.iter_mut().zip(&ready) {
                *slot = *hit;
            }
        }
        ready.len()
    }
}

/// # Safety
/// Live window, count readable IDs, spaces readable row ranks and
/// capacity exclusive output records. The slices must be disjoint.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_due(
    core: *const Browser,
    now: f64,
    wait: f64,
    pressure: bool,
    excluded: *const Id,
    count: usize,
    order: *const usize,
    spaces: usize,
    out: *mut Hit,
    capacity: usize,
) -> usize {
    unsafe {
        (&*core).due(
            now,
            wait,
            pressure,
            read(excluded, count),
            read(order, spaces),
            write(out, capacity),
        )
    }
}

/// # Safety
/// The window must be live for this read.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_child(
    core: *const Browser,
    opener: IdWrapper,
    start: usize,
) -> usize {
    unsafe { &*core }
        .sleep
        .children
        .get(&opener.bytes)
        .and_then(|children| children.range(start..).next().copied())
        .unwrap_or(usize::MAX)
}

// Only a tie in the best non-recent tier needs WebKit process weights.
// Preserve original slots so equal weights and elapsed times remain stable.
fn contenders(rows: &mut [Sleeper]) -> usize {
    let Some(best) = rows.iter().map(Sleeper::tier).min() else {
        return 0;
    };
    if best == 3 {
        // This tier is ordered solely by recency.
        if let Some(&winner) = relief_winner(rows) {
            rows[0] = winner;
            return 1;
        }
    }
    compact(rows, |row| row.tier() == best).len()
}

/// # Safety
/// Supply count exclusive, initialized candidates with distinct slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_contenders(rows: *mut Sleeper, count: usize) -> usize {
    contenders(unsafe { write(rows, count) })
}

#[derive(Default)]
pub(super) struct Probes {
    waiting: VecDeque<(usize, Id)>,
    running: HashMap<u64, Id>,
    sequence: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Probe {
    slot: usize,
    token: u64,
    pending: bool,
}

impl Probes {
    fn enqueue(&mut self, ids: &[Id]) -> bool {
        self.waiting.clear();
        if ids.is_empty() {
            return false;
        }
        let mut seen: HashSet<_> = self.running.values().copied().collect();
        self.waiting.extend(
            ids.iter()
                .copied()
                .enumerate()
                .filter(|(_, id)| seen.insert(*id)),
        );
        !self.waiting.is_empty()
    }

    fn take(&mut self, width: usize) -> Probe {
        if width == 0 {
            self.waiting.clear();
        }
        let mut probe = Probe::default();
        if self.running.len() < width {
            if let Some((slot, id)) = self.waiting.pop_front() {
                // Keep tokens monotonic across cancellations and replacements.
                self.sequence = self.sequence.wrapping_add(1).max(1);
                self.running.insert(self.sequence, id);
                probe.slot = slot;
                probe.token = self.sequence;
            }
        }
        probe.pending = !self.waiting.is_empty();
        probe
    }
}

/// # Safety
/// Exclusive window and count readable IDs, disjoint from the window.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_enqueue(
    core: *mut Browser,
    ids: *const Id,
    count: usize,
) -> bool {
    unsafe { (&mut *core).probes.enqueue(read(ids, count)) }
}

/// # Safety
/// Exclusive live window.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_take(core: *mut Browser, width: usize) -> Probe {
    unsafe { &mut *core }.probes.take(width)
}

/// # Safety
/// Exclusive live window.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_complete(core: *mut Browser, token: u64) -> bool {
    unsafe { &mut *core }
        .probes
        .running
        .remove(&token)
        .is_some()
}

/// # Safety
/// Exclusive live window.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_cancel(core: *mut Browser) {
    let probes = &mut unsafe { &mut *core }.probes;
    probes.waiting.clear();
    probes.running.clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{idle_order, scheduler::phantom_sleep_width};

    fn tab(i: usize, slot: usize) -> Record {
        Record {
            id: (i as u128).to_le_bytes(),
            awake: (i % 7) as f64,
            touched: (i as f64) * -2.0,
            slot,
            revisited: i % 9 == 1,
            asleep: i % 4 == 1,
            ..Record::default()
        }
    }

    fn visit(
        window: &mut Browser,
        parked: bool,
        offset: usize,
        row: Record,
        wall: f64,
        awake: f64,
    ) -> bool {
        unsafe {
            super::super::phantom_core_touch(
                window,
                parked,
                offset,
                row.space,
                row.slot,
                IdWrapper { bytes: row.id },
                wall,
                awake,
            )
        }
    }

    #[test]
    fn clock_updates_follow_a_shifted_shell_and_do_not_change_its_opener() {
        let mut window = Browser::default();
        let parent = tab(2, 0);
        let shell = Record {
            shell: true,
            shared: true,
            opener: parent.id,
            has_opener: true,
            ..tab(3, 1)
        };
        window.replace(false, &[parent, shell]);
        assert!(window.splice(2, 0, 0, &[tab(4, 0)]));
        assert!(visit(&mut window, false, 1, shell, 300., 90.));
        assert_eq!(window.front.recent.first().unwrap().offset, 2);
        assert_eq!(window.front.activity, [2]);
        assert_eq!(window.shared, [2]);
        assert_eq!(window.sleep.children[&parent.id], BTreeSet::from([2]));
        let mut hits = [Hit::default(); 3];
        assert_eq!(window.due(100., 20., false, &[], &[], &mut hits), 2);
        assert!(hits[..2].iter().all(|hit| hit.id != shell.id));

        // The old offset is now out of bounds. The wall and awake clocks
        // can move independently when the system clock changes.
        assert!(window.splice(3, 0, 2, &[]));
        assert!(visit(&mut window, false, 1, shell, 300., 70.));
        assert_eq!(window.due(100., 20., false, &[], &[], &mut hits), 1);
        assert_eq!((hits[0].id, hits[0].slot), (shell.id, 0));
        assert_eq!(window.sleep.children[&parent.id], BTreeSet::from([0]));
        let mut sleeping = window.front.records[0];
        sleeping.asleep = true;
        assert!(window.patch(false, 0, sleeping));
        assert!(visit(&mut window, false, 1, shell, 400., 10.));
        assert!(window.sleep.live.is_empty());
        assert_eq!(window.front.records[0].awake, 10.);
        assert_eq!(window.front.recent.first().unwrap().touched, 400.);
    }

    #[test]
    fn duplicate_and_parked_touches_require_the_exact_occurrence() {
        let mut window = Browser::default();
        let first = tab(2, 0);
        let second = tab(2, 1);
        let away = Record { space: 2, ..first };
        let other = Record { space: 3, ..first };
        window.replace(false, &[first, second]);
        window.replace(true, &[away, other]);
        assert!(visit(&mut window, false, 1, second, 50., 5.));
        assert!(visit(&mut window, true, 1, other, 60., 6.));
        assert!(!visit(&mut window, false, 0, second, 90., 9.));
        assert!(!visit(&mut window, false, 2, tab(2, 2), 90., 9.));
        assert!(!visit(&mut window, true, 0, other, 90., 9.));
        assert!(!visit(&mut window, true, 1, away, 90., 9.));
        assert_eq!(window.front.records[0].touched, first.touched);
        assert_eq!(window.front.records[1].touched, 50.);
        assert_eq!(window.away.records[0].awake, away.awake);
        assert_eq!(window.away.records[1].awake, 6.);
        assert_eq!(window.sleep.live.len(), 4);
    }

    #[test]
    fn deadline_uses_elapsed_awake_time_and_capacity_is_all_or_nothing() {
        let mut window = Browser::default();
        let mut row: Vec<_> = (0..600).map(|i| tab(i, i)).collect();
        for record in &mut row {
            record.asleep = true;
        }
        row[40].asleep = false;
        row[40].awake = 0.1;
        row[52].asleep = false;
        row[52].awake = 0.1;
        window.replace(false, &row);
        assert_eq!(window.sleep.live.len(), 2);
        let mut hits = [Hit::default(); 2];
        let wait = 0.3_f64 - 0.1;
        assert_eq!(window.due(0.3, 0.2, false, &[], &[], &mut hits), 0);
        assert_eq!(window.due(0.3, wait, false, &[], &[], &mut hits[..1]), 2);
        assert_eq!(hits[0], Hit::default());
        assert_eq!(window.due(0.3, wait, false, &[], &[], &mut hits), 2);
        assert_eq!(hits.map(|hit| hit.slot), [40, 52]);
        assert_eq!(
            window.due(0.3, wait, false, &[row[40].id], &[], &mut hits),
            1
        );
        assert_eq!(hits[0].slot, 52);
        row[52].awake = f64::NAN;
        assert!(window.patch(false, 52, row[52]));
        assert_eq!(window.due(0.3, wait, true, &[], &[], &mut hits), 1);
        assert_eq!(hits[0].slot, 40);
    }

    #[test]
    fn indexed_results_match_snapshot_across_splices_sleep_wake_and_space_ties() {
        let mut window = Browser::default();
        let mut front: Vec<_> = (0..126).map(|i| tab(i, i)).collect();
        let mut away: Vec<_> = (0..32)
            .map(|i| Record {
                space: i / 16,
                ..tab(i + 140, i % 16)
            })
            .collect();
        away[5].id = front[5].id;
        let excluded = [front[5].id, front[20].id, away[7].id];
        window.replace(false, &front);
        window.replace(true, &away);
        let mut hits = [Hit::default(); 192];
        for i in 0..300 {
            let at = (23 * i) % front.len();
            if i % 2 == 0 {
                let added = tab(200 + i, at);
                assert!(window.splice(front.len(), at, 0, &[added]));
                front.insert(at, added);
            } else {
                assert!(window.splice(front.len(), at, 1, &[]));
                front.remove(at);
            }
            for (slot, row) in front.iter_mut().enumerate() {
                row.slot = slot;
            }
            let parked = i % 3 == 0;
            let pool = if parked { &mut away } else { &mut front };
            let n = (i * 19) % pool.len();
            let row = &mut pool[n];
            row.asleep = !row.asleep;
            row.revisited = !row.revisited;
            row.awake = (i % 11) as f64;
            assert!(window.patch(parked, n, *row));
            // Dictionary enumeration is the reverse of the two switcher spaces.
            let all: Vec<_> = front.iter().chain(&away[16..]).chain(&away[..16]).collect();
            let wait = (i % 8) as f64;
            let awake: Vec<_> = all.iter().enumerate().filter(|(_, r)| !r.asleep).collect();
            assert_eq!(window.sleep.live.len(), awake.len());
            let mut snapshot: Vec<_> = awake
                .iter()
                .map(|&(slot, r)| Sleeper {
                    slot,
                    idle: 9.0 - r.awake,
                    revisited: r.revisited,
                    recent: usize::from(excluded.contains(&r.id)),
                    ..Sleeper::default()
                })
                .collect();
            let expected = idle_order(&mut snapshot, wait);
            let count = window.due(9.0, wait, false, &excluded, &[1, 0], &mut hits);
            assert_eq!(count, expected);
            let ids: Vec<_> = hits[..count].iter().map(|h| h.id).collect();
            assert_eq!(
                ids,
                snapshot[..expected]
                    .iter()
                    .map(|r| all[r.slot].id)
                    .collect::<Vec<_>>()
            );
            let count = window.due(9.0, wait, true, &[], &[1, 0], &mut hits);
            let ids: Vec<_> = hits[..count].iter().map(|h| h.id).collect();
            assert_eq!(
                ids,
                awake
                    .iter()
                    .filter(|(_, r)| 9.0 - r.awake >= wait)
                    .map(|(_, r)| r.id)
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn child_lookups_survive_shifts_reparenting_and_replacement() {
        let mut window = Browser::default();
        let opener = [12; 16];
        let other = [22; 16];
        let child = |i| Record {
            has_opener: true,
            opener,
            ..tab(i, i)
        };
        window.replace(false, &[tab(0, 0), child(1), child(2)]);
        window.replace(true, &[child(0)]);
        let find = |w: &Browser, id, start| unsafe {
            phantom_core_child(w, IdWrapper { bytes: id }, start)
        };
        assert_eq!(find(&window, opener, 0), 1);
        assert_eq!(find(&window, opener, 2), 2);
        assert!(window.splice(3, 0, 1, &[]));
        assert_eq!(find(&window, opener, 0), 0);
        let moved = Record {
            opener: other,
            slot: 0,
            ..child(1)
        };
        assert!(window.patch(false, 0, moved));
        assert_eq!(find(&window, other, 0), 0);
        assert_eq!(find(&window, opener, 0), 1);
        assert!(!window.patch(false, 1, moved));
        window.replace(false, &[tab(1, 0)]);
        assert_eq!(find(&window, opener, 0), usize::MAX);
        assert!(window.sleep.children.is_empty());
    }

    #[test]
    fn shortlist_preserves_full_ranking_and_measures_only_the_winning_tier() {
        for mask in 0..4096 {
            let rows: Vec<_> = (0..4)
                .map(|slot| {
                    let flags = mask >> (3 * slot);
                    Sleeper {
                        slot,
                        bytes: ((slot * 3 + mask) % 5) as u64,
                        idle: (slot % 3) as f64,
                        revisited: flags & 1 != 0,
                        last_resort: flags & 2 != 0,
                        recent: if flags & 4 != 0 { 4 - slot } else { 0 },
                    }
                })
                .collect();
            let expected = crate::relief(&rows);
            let mut cold = rows.clone();
            for row in &mut cold {
                row.bytes = 0;
            }
            let count = contenders(&mut cold);
            for row in &mut cold[..count] {
                if count > 1 {
                    assert_eq!(row.recent, 0);
                    row.bytes = rows[row.slot].bytes;
                }
            }
            assert_eq!(crate::relief(&cold[..count]), expected);
        }
        assert_eq!(contenders(&mut []), 0);
    }

    #[test]
    fn replacement_preserves_running_probes_and_late_replies_are_harmless() {
        let mut window = Browser::default();
        let [a, b, c, d] = [1, 2, 3, 4].map(|x| [x; 16]);
        let core = &mut window as *mut Browser;
        let enqueue =
            |jobs: &[Id]| unsafe { phantom_core_enqueue(core, jobs.as_ptr(), jobs.len()) };
        let take = |width| unsafe { phantom_core_take(core, width) };
        let finish = |probe: Probe| unsafe { phantom_core_complete(core, probe.token) };
        assert!(enqueue(&[a, a, b, b, c]));
        let first = take(phantom_sleep_width(true, 1));
        let second = take(2);
        assert_eq!((first.slot, second.slot), (0, 2));
        assert!(second.pending);
        assert!(enqueue(&[b, d, a, d]));
        assert_eq!(take(2).token, 0);
        assert!(finish(second));
        assert!(!finish(second));
        assert_eq!(take(phantom_sleep_width(false, 2)).token, 0);
        let next = take(4);
        assert_eq!(next.slot, 1);
        assert!(!next.pending);
        assert!(enqueue(&[c]));
        assert!(!take(phantom_sleep_width(false, 4)).pending);
        assert_eq!(take(4).token, 0);
        unsafe { phantom_core_cancel(core) };
        assert!(enqueue(&[a]));
        let replacement = take(1);
        assert!(!finish(first));
        assert!(!finish(next));
        assert!(finish(replacement));
        assert!(!enqueue(&[]));
    }
}
