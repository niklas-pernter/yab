//! A window owns one core. Row offsets are valid only for the lifetime of
//! a snapshot. No host pointer or borrowed byte slice survives a call.
use super::{read, write, Pair};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};

type Id = [u8; 16];

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Record {
    id: Id,
    touched: f64,
    space: usize,
    slot: usize,
    agent: bool,
    retained: bool,
    asleep: bool,
    guest: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Hit {
    id: Id,
    space: usize,
    slot: usize,
    parked: bool,
}

#[derive(Clone, Copy)]
struct Rank {
    touched: f64,
    parked: bool,
    offset: usize,
}
impl Ord for Rank {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .touched
            .total_cmp(&self.touched)
            .then(self.parked.cmp(&other.parked))
            .then(self.offset.cmp(&other.offset))
    }
}
impl PartialOrd for Rank {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl PartialEq for Rank {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for Rank {}

#[derive(Default)]
struct Pool {
    records: Vec<Record>,
    first: HashMap<Id, usize>,
    groups: HashMap<Id, Id>,
}

#[derive(Default)]
pub struct Browser {
    pub(super) folders: super::folders::FolderPlan,
    front: Pool,
    away: Pool,
    recent: BTreeSet<Rank>,
    focus: Option<Id>,
}

impl Browser {
    fn replace(&mut self, parked: bool, records: &[Record]) {
        let pool = if parked {
            &mut self.away
        } else {
            &mut self.front
        };
        for (offset, tab) in pool.records.iter().enumerate() {
            self.recent.remove(&Rank {
                touched: tab.touched,
                parked,
                offset,
            });
        }
        pool.records.clear();
        pool.records.extend_from_slice(records);
        pool.first.clear();
        for (offset, tab) in records.iter().enumerate() {
            pool.first.entry(tab.id).or_insert(offset);
            self.recent.insert(Rank {
                touched: tab.touched,
                parked,
                offset,
            });
        }
    }

    fn splits(&mut self, parked: bool, pairs: &[Pair]) {
        let groups = if parked {
            &mut self.away.groups
        } else {
            &mut self.front.groups
        };
        groups.clear();
        for pair in pairs {
            groups.entry(pair.first).or_insert(pair.first);
            groups.entry(pair.second).or_insert(pair.first);
        }
    }

    fn patch(&mut self, parked: bool, offset: usize, update: Record) -> bool {
        let pool = if parked {
            &mut self.away
        } else {
            &mut self.front
        };
        let Some(old) = pool.records.get_mut(offset) else {
            return false;
        };
        if old.id != update.id || old.slot != update.slot || old.space != update.space {
            return false;
        }
        if old.touched.total_cmp(&update.touched) != Ordering::Equal {
            self.recent.remove(&Rank {
                touched: old.touched,
                parked,
                offset,
            });
            self.recent.insert(Rank {
                touched: update.touched,
                parked,
                offset,
            });
        }
        *old = update;
        true
    }

    // Space order decides which copy of a shared tab wins, before applying
    // guest/agent exclusions. A split collapses only after eligibility.
    fn walk(&self, all: bool, hits: &mut [Hit]) -> usize {
        if hits.is_empty() {
            return 0;
        }
        let mut taken = HashSet::new();
        let mut n = 0;
        let focus = self.focus.and_then(|id| self.front.first.get(&id)).copied();
        let first = focus.map(|offset| Rank {
            offset,
            parked: false,
            touched: 0.0,
        });
        let rest = self
            .recent
            .iter()
            .copied()
            .filter(|r| r.parked || Some(r.offset) != focus);
        for rank in first.into_iter().chain(rest) {
            let tab = if rank.parked {
                if !all {
                    continue;
                }
                let t = &self.away.records[rank.offset];
                if t.guest
                    || t.agent
                    || self.front.first.contains_key(&t.id)
                    || self.away.first.get(&t.id) != Some(&rank.offset)
                {
                    continue;
                }
                t
            } else {
                &self.front.records[rank.offset]
            };
            if (tab.agent && Some(tab.id) != self.focus) || (tab.asleep && tab.retained) {
                continue;
            }
            if let Some(group) = self
                .front
                .groups
                .get(&tab.id)
                .or_else(|| self.away.groups.get(&tab.id))
            {
                if !taken.insert(*group) {
                    continue;
                }
            }
            hits[n] = Hit {
                id: tab.id,
                space: tab.space,
                slot: tab.slot,
                parked: rank.parked,
            };
            n += 1;
            if n == hits.len() {
                break;
            }
        }
        n
    }

    fn back(&self, leaving: Id, live: bool, out: &mut [usize]) -> usize {
        let mut n = 0;
        for rank in &self.recent {
            if n == out.len() {
                break;
            }
            if rank.parked {
                continue;
            }
            let tab = &self.front.records[rank.offset];
            if tab.id == leaving || tab.agent || (tab.asleep && (live || tab.retained)) {
                continue;
            }
            out[n] = tab.slot;
            n += 1;
        }
        n
    }
}

/// For each visible page retain it and its first live neighbors.
/// A recently used page only keeps its own surface. Return a sentinel
/// on ambiguous identity so the host can use the row-based algorithm.
///
/// # Safety
/// Borrow a live window, count IDs (visible first) and an independent
/// output of capacity slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_near(
    core: *const Browser,
    ids: *const Id,
    visible: usize,
    count: usize,
    out: *mut usize,
    capacity: usize,
) -> usize {
    let pool = unsafe { &(*core).front };
    let row = &pool.records;
    if pool.first.len() != row.len() || capacity < count.saturating_add(visible.saturating_mul(2)) {
        return usize::MAX;
    }
    let out = unsafe { write(out, capacity) };
    let mut n = 0;
    for (i, id) in unsafe { read(ids, count) }.iter().enumerate() {
        let Some(&at) = pool.first.get(id) else {
            continue;
        };
        if row[at].asleep {
            continue;
        }
        out[n] = at;
        n += 1;
        if i < visible {
            if let Some(left) = row[..at].iter().rposition(|r| !r.asleep) {
                out[n] = left;
                n += 1;
            }
            if let Some(right) = row[at + 1..].iter().position(|r| !r.asleep) {
                out[n] = at + 1 + right;
                n += 1;
            }
        }
    }
    n
}

#[no_mangle]
pub extern "C" fn phantom_core_new() -> *mut Browser {
    Box::into_raw(Box::default())
}

/// # Safety
/// Must be the sole remaining owner of a live core from phantom_core_new.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_free(core: *mut Browser) {
    if !core.is_null() {
        drop(unsafe { Box::from_raw(core) })
    }
}

/// # Safety
/// Exclusive live core and a disjoint borrowed array of count records.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_replace(
    core: *mut Browser,
    parked: bool,
    records: *const Record,
    count: usize,
) {
    unsafe { (&mut *core).replace(parked, read(records, count)) }
}

/// # Safety
/// Exclusive live core and a disjoint borrowed array of count pairs.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_splits(
    core: *mut Browser,
    parked: bool,
    pairs: *const Pair,
    count: usize,
) {
    unsafe { (&mut *core).splits(parked, read(pairs, count)) }
}

/// # Safety
/// Exclusive live core, with no concurrent reads or writes.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_patch(
    core: *mut Browser,
    parked: bool,
    offset: usize,
    record: Record,
) -> bool {
    unsafe { (&mut *core).patch(parked, offset, record) }
}

/// # Safety
/// Exclusive live core. The id must be readable or null to clear focus.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_focus(core: *mut Browser, id: *const Id) {
    unsafe { (*core).focus = id.as_ref().copied() }
}

/// # Safety
/// Borrow a live core without mutation for this call.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_find(core: *const Browser, id: IdWrapper) -> usize {
    let c = unsafe { &*core };
    c.front
        .first
        .get(&id.bytes)
        .copied()
        .unwrap_or(c.front.records.len())
}

#[repr(C)]
pub struct IdWrapper {
    bytes: Id,
}

/// # Safety
/// Borrow a live core and an independent exclusive output of capacity hits.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_recent(
    core: *const Browser,
    all: bool,
    out: *mut Hit,
    capacity: usize,
) -> usize {
    unsafe { (&*core).walk(all, write(out, capacity)) }
}

/// # Safety
/// Borrow a live core and a disjoint exclusive output of capacity slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_back(
    core: *const Browser,
    leaving: IdWrapper,
    live: bool,
    out: *mut usize,
    capacity: usize,
) -> usize {
    unsafe { (&*core).back(leaving.bytes, live, write(out, capacity)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(i: u8) -> Record {
        Record {
            id: [i; 16],
            touched: i as f64,
            slot: i as usize,
            ..Record::default()
        }
    }

    #[test]
    fn incremental_updates_match_snapshot_sort_and_ties() {
        let mut core = Browser::default();
        let mut row: Vec<_> = (0..180).map(record).collect();
        let pairs: Vec<_> = (0..14)
            .map(|i| Pair {
                first: [i; 16],
                second: [i + 19; 16],
            })
            .collect();
        core.replace(false, &row);
        core.splits(false, &pairs);
        for i in 0..256 {
            let at = i * 71 % row.len();
            let focus = row[i % row.len()].id;
            core.focus = Some(focus);
            let item = &mut row[at];
            item.touched = (i % 43) as f64;
            item.asleep = i % 3 == 0;
            item.retained = i % 7 == 0;
            item.agent = i % 5 == 0;
            assert!(core.patch(false, at, *item));
            let mut prior: Vec<_> = row
                .iter()
                .map(|r| super::super::Tab {
                    id: r.id,
                    touched: r.touched,
                    slot: r.slot,
                    agent: r.agent,
                    active: r.id == focus,
                    retained: r.retained,
                    asleep: r.asleep,
                })
                .collect();
            let mut slots = [0; 8];
            let got = core.back(focus, i % 2 == 0, &mut slots);
            let expected = super::super::back(
                &prior
                    .iter()
                    .copied()
                    .filter(|t| t.id != focus)
                    .collect::<Vec<_>>(),
                i % 2 == 0,
            );
            assert_eq!(slots[..got].first().copied(), expected);
            let mut hits = vec![Hit::default(); i % 200];
            let n = core.walk(false, &mut hits);
            let old = super::super::switch_order(&mut prior, &pairs, hits.len());
            assert_eq!(n, old);
            assert!(hits[..n]
                .iter()
                .map(|h| h.id)
                .eq(prior[..old].iter().map(|r| r.id)));
        }
    }

    #[test]
    fn parked_priority_survives_replacement_and_stale_updates() {
        let mut core = Browser::default();
        let guest = Record {
            guest: true,
            ..record(5)
        };
        core.replace(false, &[record(1), record(4)]);
        core.replace(true, &[guest, record(5), record(4), record(6)]);
        core.splits(
            true,
            &[Pair {
                first: [4; 16],
                second: [6; 16],
            }],
        );
        core.focus = Some([1; 16]);
        let mut out = [Hit::default(); 8];
        assert_eq!(core.walk(true, &mut out), 2);
        assert_eq!((out[0].id, out[1].id), ([1; 16], [6; 16]));
        assert!(out[1].parked);
        assert_eq!(core.walk(false, &mut out), 2);
        assert_eq!(out[1].id, [4; 16]);
        core.replace(false, &[record(2)]);
        assert!(!core.patch(false, 0, record(1)));
        assert!(!core.patch(false, 1, record(4)));
        assert!(core.patch(true, 0, record(5)));
        assert_eq!(core.walk(true, &mut out), 3);
        assert_eq!(
            out[..3].iter().map(|h| h.id[0]).collect::<Vec<_>>(),
            [6, 5, 2]
        );
        core.replace(true, &[]);
        assert_eq!(core.walk(true, &mut out), 1);
    }

    #[test]
    fn previews_skip_sleepers_and_respect_capacity() {
        let mut core = Browser::default();
        let mut row: Vec<_> = (0..8).map(record).collect();
        row[2].asleep = true;
        row[4].asleep = true;
        core.replace(false, &row);
        let ids = [[3; 16], [7; 16]];
        let mut out = [0; 4];
        unsafe {
            assert_eq!(
                phantom_core_near(&core, ids.as_ptr(), 1, 2, out.as_mut_ptr(), 3),
                usize::MAX
            );
            assert_eq!(
                phantom_core_near(&core, ids.as_ptr(), 1, 2, out.as_mut_ptr(), 4),
                4
            );
        }
        assert_eq!(out, [3, 1, 5, 7]);
    }
}
