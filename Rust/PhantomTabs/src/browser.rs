//! A window owns one core. Row offsets are valid only for the lifetime of
//! a snapshot. No host pointer or borrowed byte slice survives a call.
use super::{read, write, Pair};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};

mod bulk;
mod owners;
mod reorder;
mod sleep;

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
    parent: Id,
    linked: bool,
    pub(super) pin: bool,
    kept: bool,
    revisited: bool,
    has_opener: bool,
    shared: bool,
    shell: bool,
    opener: Id,
    awake: f64,
    page: usize,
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

impl Rank {
    /// Bitwise equality agrees with total_cmp, including signed zero.
    fn move_clock(index: &mut BTreeSet<Self>, parked: bool, offset: usize, from: f64, to: f64) {
        if from.to_bits() == to.to_bits() {
            return;
        }
        let old = Self {
            touched: from,
            parked,
            offset,
        };
        index.remove(&old);
        index.insert(Self { touched: to, ..old });
    }
}

#[derive(Default)]
struct Pool {
    recent: BTreeSet<Rank>,
    activity: Vec<usize>,
    records: Vec<Record>,
    first: HashMap<Id, usize>,
    pages: owners::Pages,
    groups: HashMap<Id, Id>,
}

#[derive(Default)]
pub struct Browser {
    pub(super) folders: super::folders::FolderPlan,
    front: Pool,
    shared: Vec<usize>,
    grid: Option<super::pin_grid::Grid>,
    away: Pool,
    focus: Option<Id>,
    counts: Counts,
    left: Vec<Id>,
    unlisted: HashSet<Id>,
    sleep: sleep::Index,
    probes: sleep::Probes,
}

// Count flags independently. Pinning a kept tab can briefly leave both
// set, and a divider is visible only when at least one tab has neither.
#[repr(C)]
#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub struct Counts {
    pins: usize,
    kept: usize,
    loose: usize,
}

impl Counts {
    fn boundary(self) -> usize {
        self.pins + self.kept
    }

    fn add(&mut self, tab: &Record) {
        self.pins += usize::from(tab.pin);
        self.kept += usize::from(tab.kept);
        self.loose += usize::from(!tab.pin && !tab.kept);
    }

    fn remove(&mut self, tab: &Record) {
        self.pins -= usize::from(tab.pin);
        self.kept -= usize::from(tab.kept);
        self.loose -= usize::from(!tab.pin && !tab.kept);
    }
}

impl Browser {
    pub(super) fn pin_row(&self) -> (&[Record], usize) {
        (&self.front.records, self.counts.boundary())
    }

    pub(super) fn pin_grid(&mut self) -> &super::pin_grid::Grid {
        let row = &self.front;
        self.grid.get_or_insert_with(|| {
            super::pin_grid::Grid::new(
                row.records.iter().map(|r| (r.id, r.pin)),
                &row.groups,
                |id| row.first.get(id).is_some_and(|&i| row.records[i].pin),
            )
        })
    }

    fn replace(&mut self, parked: bool, records: &[Record]) {
        if !parked {
            self.grid = None;
            self.shared.clear();
            self.counts = Counts::default();
        }
        let pool = if parked {
            &mut self.away
        } else {
            &mut self.front
        };
        for (offset, tab) in pool.records.iter().enumerate() {
            self.sleep.remove(tab, parked, offset);
        }
        pool.recent.clear();
        pool.activity.clear();
        pool.records.clear();
        pool.records.extend_from_slice(records);
        pool.first.clear();
        pool.pages.clear();
        for (offset, tab) in records.iter().enumerate() {
            pool.first.entry(tab.id).or_insert(offset);
            if tab.shell || (!parked && tab.agent) {
                pool.activity.push(offset);
            }
            if !parked {
                self.counts.add(tab);
                if tab.shared {
                    self.shared.push(offset);
                }
            }
            pool.pages.add(tab.page, offset);
            self.sleep.insert(tab, parked, offset);
            pool.recent.insert(Rank {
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
            self.grid = None;
            &mut self.front.groups
        };
        groups.clear();
        for pair in pairs {
            groups.entry(pair.first).or_insert(pair.first);
            groups.entry(pair.second).or_insert(pair.first);
        }
    }

    // Only a unique front row can be edited without replacing its epoch.
    // Exact offsets distinguish two live occurrences with the same saved ID.
    fn registration(
        &self,
        parked: bool,
        offset: usize,
        space: usize,
        slot: usize,
        id: Id,
    ) -> Option<usize> {
        let pool = if parked { &self.away } else { &self.front };
        if let Some(record) = pool.records.get(offset) {
            if record.id == id {
                return (record.space == space && record.slot == slot).then_some(offset);
            }
        }
        if parked || slot != offset || space != 0 || pool.first.len() != pool.records.len() {
            return None;
        }
        pool.first.get(&id).copied()
    }

    fn touch(&mut self, parked: bool, offset: usize, touched: f64, awake: f64) {
        let pool = if parked {
            &mut self.away
        } else {
            &mut self.front
        };
        let tab = &mut pool.records[offset];
        Rank::move_clock(&mut pool.recent, parked, offset, tab.touched, touched);
        self.sleep.touch(tab, awake, parked, offset);
        tab.touched = touched;
        tab.awake = awake;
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
        Rank::move_clock(
            &mut pool.recent,
            parked,
            offset,
            old.touched,
            update.touched,
        );
        if !parked {
            if old.shared != update.shared {
                match self.shared.binary_search(&offset) {
                    Err(at) if update.shared => self.shared.insert(at, offset),
                    Ok(at) if !update.shared => {
                        self.shared.remove(at);
                    }
                    _ => return false,
                }
            }
            if old.pin != update.pin {
                self.grid = None;
            }
            if old.pin != update.pin || old.kept != update.kept {
                self.counts.remove(old);
                self.counts.add(&update);
            }
        }
        let was_active = old.shell || (!parked && old.agent);
        let active = update.shell || (!parked && update.agent);
        if was_active != active {
            match pool.activity.binary_search(&offset) {
                Err(at) if active => pool.activity.insert(at, offset),
                Ok(at) if !active => {
                    pool.activity.remove(at);
                }
                _ => return false,
            }
        }
        self.sleep.patch(old, &update, parked, offset);
        if old.page != update.page {
            pool.pages.remove(old.page, offset);
            pool.pages.add(update.page, offset);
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
        // A local walk never traverses parked tabs, even when the other
        // spaces contain hundreds of more recently activated pages. For
        // cross-space walks merge the two ordered iterators on demand.
        let mut front = self.front.recent.iter().copied().peekable();
        let mut away = self.away.recent.iter().copied().peekable();
        let rest = std::iter::from_fn(|| {
            if !all {
                return front.next();
            }
            match (front.peek(), away.peek()) {
                (_, None) => front.next(),
                (Some(a), Some(b)) if a <= b => front.next(),
                _ => away.next(),
            }
        })
        .filter(|r| r.parked || Some(r.offset) != focus);
        for rank in first.into_iter().chain(rest) {
            let tab = if rank.parked {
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
        for rank in &self.front.recent {
            if n == out.len() {
                break;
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

// A contiguous insertion or removal keeps the row epoch alive. The
// host detaches removed objects before their IDs can be reused. Pure
// permutations use reorder. Mixed edits rebuild the snapshot.
impl Browser {
    fn splice(&mut self, previous: usize, at: usize, removed: usize, added: &[Record]) -> bool {
        let pool = &mut self.front;
        if previous != pool.records.len()
            || pool.first.len() != previous
            || at > previous
            || removed > previous - at
            || (removed != 0 && !added.is_empty())
        {
            return false;
        }
        let mut seen = HashSet::new();
        for (i, r) in added.iter().enumerate() {
            if r.slot != at + i
                || r.space != 0
                || pool.first.contains_key(&r.id)
                || (added.len() > 1 && !seen.insert(r.id))
            {
                return false;
            }
        }
        self.grid = None;
        let unchanged = self.shared.partition_point(|&slot| slot < at);
        self.shared.truncate(unchanged);
        let unchanged = pool.activity.partition_point(|&slot| slot < at);
        pool.activity.truncate(unchanged);
        for r in &pool.records[at..] {
            self.sleep.remove(r, false, r.slot);
            pool.recent.remove(&Rank {
                touched: r.touched,
                parked: false,
                offset: r.slot,
            });
        }
        for r in &pool.records[at..at + removed] {
            pool.pages.remove(r.page, r.slot);
            pool.first.remove(&r.id);
            self.counts.remove(r);
        }
        for r in added {
            pool.pages.add(r.page, r.slot);
            self.counts.add(r);
        }
        pool.records.splice(at..at + removed, added.iter().copied());
        for (i, r) in pool.records.iter_mut().enumerate().skip(at) {
            if r.slot != i {
                pool.pages.relocate(r.page, r.slot, i);
            }
            r.slot = i;
            if r.shared {
                self.shared.push(i);
            }
            if r.shell || r.agent {
                pool.activity.push(i);
            }
            self.sleep.insert(r, false, i);
            pool.first.insert(r.id, i);
            pool.recent.insert(Rank {
                touched: r.touched,
                parked: false,
                offset: i,
            });
        }
        true
    }

    fn place(&self, source: usize, paired: bool, at_end: bool) -> usize {
        let row = &self.front.records;
        if at_end {
            return row.len();
        }
        super::workspace::landing(row.len(), source, self.counts.boundary(), paired, |i| {
            let tab = &row[i];
            (tab.id, tab.linked.then_some(tab.parent))
        })
    }
}

/// # Safety
/// Exclusive window with a separate readable input of count records.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_splice(
    core: *mut Browser,
    previous: usize,
    at: usize,
    removed: usize,
    added: *const Record,
    count: usize,
) -> bool {
    unsafe { (&mut *core).splice(previous, at, removed, read(added, count)) }
}

/// # Safety
/// Borrow a live window for the call. A source past the row means no opener.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_place(
    core: *const Browser,
    source: usize,
    paired: bool,
    at_end: bool,
) -> usize {
    unsafe { (&*core).place(source, paired, at_end) }
}

/// Retain a small MRU independently of touches (which also include
/// pages opened in the background). A null ID clears the window history.
///
/// # Safety
/// Exclusive core and a disjoint readable ID, or null.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_left(core: *mut Browser, id: *const Id, limit: usize) {
    let core = unsafe { &mut *core };
    if let Some(id) = unsafe { id.as_ref() } {
        core.left.retain(|old| old != id);
        core.left.insert(0, *id);
        core.left.truncate(limit);
    } else {
        core.left.clear();
    }
}

/// Some parked rows belong to the transient Mail space or are still
/// being restored. They can be protected from sleep but never offered.
///
/// # Safety
/// Exclusive core and count disjoint readable IDs.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_unlisted(core: *mut Browser, ids: *const Id, count: usize) {
    let core = unsafe { &mut *core };
    core.unlisted.clear();
    core.unlisted.extend(unsafe { read(ids, count) });
}

/// # Safety
/// Live core and a separate writable output with capacity ID slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_history(
    core: *const Browser,
    open_only: bool,
    out: *mut Id,
    capacity: usize,
) -> usize {
    let core = unsafe { &*core };
    let mut n = 0;
    for (slot, id) in unsafe { write(out, capacity) }
        .iter_mut()
        .zip(core.left.iter().filter(|id| {
            !open_only
                || (Some(**id) != core.focus
                    && (core.front.first.contains_key(*id)
                        || core.away.first.contains_key(*id)
                        || core.unlisted.contains(*id)))
        }))
    {
        *slot = *id;
        n += 1;
    }
    n
}

// Closing the first page returns to the most recent eligible tab. On
// consecutive closes prefer the original opener, then the neighbor above
// and finally the one below. Only the host can check a live agent seal.
impl Browser {
    fn close_order(
        &self,
        leaving: Id,
        source: Option<Id>,
        repeat: bool,
        mail: bool,
        out: &mut [usize],
    ) -> usize {
        if !repeat && !mail {
            return self.back(leaving, false, out);
        }
        let row = &self.front.records;
        let Some(&at) = self.front.first.get(&leaving) else {
            return 0;
        };
        let opener = source
            .and_then(|id| self.front.first.get(&id).copied())
            .filter(|&i| {
                let r = &row[i];
                r.id != leaving && !r.agent && !(r.retained && r.asleep)
            });
        let adjacent = (0..at).rev().chain(at + 1..row.len()).filter(|&i| {
            let r = &row[i];
            Some(i) != opener && r.id != leaving && (mail || (!r.retained && !r.agent))
        });
        let mut n = 0;
        for (slot, i) in out.iter_mut().zip(opener.into_iter().chain(adjacent)) {
            *slot = i;
            n += 1;
        }
        n
    }
}

/// # Safety
/// Live window, optional readable opener and capacity distinct writable slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_after_close(
    core: *const Browser,
    leaving: IdWrapper,
    source: *const Id,
    repeat: bool,
    mail: bool,
    out: *mut usize,
    capacity: usize,
) -> usize {
    unsafe {
        (&*core).close_order(
            leaving.bytes,
            source.as_ref().copied(),
            repeat,
            mail,
            write(out, capacity),
        )
    }
}

/// For each visible page retain it and its first live neighbors.
/// A recently used page only keeps its own surface. Return a sentinel
/// on ambiguous identity so the host can use the row-based algorithm.
///
/// # Safety
/// Borrow a live window, the visible IDs and an independent output of
/// capacity slots. The last two destinations are already in this window.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_near(
    core: *const Browser,
    ids: *const Id,
    visible: usize,
    out: *mut usize,
    capacity: usize,
) -> usize {
    let core = unsafe { &*core };
    let pool = &core.front;
    let row = &pool.records;
    let recent = core.left.iter().take(2);
    if pool.first.len() != row.len()
        || capacity < visible.saturating_mul(3).saturating_add(recent.len())
    {
        return usize::MAX;
    }
    let out = unsafe { write(out, capacity) };
    let mut n = 0;
    for (i, id) in unsafe { read(ids, visible) }
        .iter()
        .chain(recent)
        .enumerate()
    {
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

// Status pulses should cost one visit per candidate, even when all the
// neighboring pages sleep. Writes are grouped by space and retain tab order.
/// # Safety
/// Lend a live core and an exclusive, initialized buffer of capacity hits.
/// A zero-length query returns the required length without writing.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_activity(
    core: &Browser,
    parked: bool,
    shells: bool,
    out: *mut Hit,
    capacity: usize,
) -> usize {
    let pool = if parked { &core.away } else { &core.front };
    let output = unsafe { write(out, capacity) };
    let mut count = 0;
    for &offset in &pool.activity {
        let tab = &pool.records[offset];
        let eligible = if shells {
            tab.shell
        } else {
            !parked && tab.agent
        };
        if eligible {
            if let Some(hit) = output.get_mut(count) {
                *hit = Hit {
                    id: tab.id,
                    space: tab.space,
                    slot: tab.slot,
                    parked,
                };
            }
            count += 1;
        }
    }
    count
}

/// # Safety
/// Borrow a live core and an exclusive count. The slot slice belongs to
/// the current row and expires on the next mutation of the core.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_shared(core: &Browser, count: &mut usize) -> *const usize {
    *count = core.shared.len();
    core.shared.as_ptr()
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
    let window = unsafe { &mut *core };
    let mut record = record;
    let Some(index) = window.registration(parked, offset, record.space, record.slot, record.id)
    else {
        return false;
    };
    if index != offset {
        record.slot = index;
    }
    window.patch(parked, index, record)
}

/// # Safety
/// Exclusive live window. Use the original registration from this epoch.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_touch(
    core: *mut Browser,
    parked: bool,
    offset: usize,
    space: usize,
    slot: usize,
    id: IdWrapper,
    touched: f64,
    awake: f64,
) -> bool {
    let window = unsafe { &mut *core };
    let Some(index) = window.registration(parked, offset, space, slot, id.bytes) else {
        return false;
    };
    window.touch(parked, index, touched, awake);
    true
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

// A closing page can synchronously remove or move another tab. Consult the
// current row. During a transfer with duplicate IDs the caller must still
// remove all occurrences by ID.
#[no_mangle]
pub extern "C" fn phantom_core_remove_slot(core: &Browser, id: IdWrapper, count: usize) -> usize {
    let front = &core.front;
    if front.records.len() != count || front.first.len() != count {
        return count;
    }
    front.first.get(&id.bytes).copied().unwrap_or(count)
}

#[no_mangle]
pub extern "C" fn phantom_core_counts(core: &Browser) -> Counts {
    core.counts
}

#[repr(C)]
pub struct IdWrapper {
    pub(super) bytes: Id,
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
    fn only_live_front_row_pins_and_kept_tabs_count() {
        let mut core = Browser::default();
        let mut row: Vec<_> = (0..4).map(record).collect();
        row[1].pin = true;
        row[2].kept = true;
        core.replace(false, &row);
        core.replace(true, &row);
        assert_eq!(
            phantom_core_counts(&core),
            Counts {
                pins: 1,
                kept: 1,
                loose: 2
            }
        );
        row[1].kept = true;
        assert!(core.patch(false, 1, row[1]));
        assert_eq!(
            phantom_core_counts(&core),
            Counts {
                pins: 1,
                kept: 2,
                loose: 2
            }
        );
        assert!(core.splice(4, 1, 2, &[]));
        assert_eq!(
            phantom_core_counts(&core),
            Counts {
                pins: 0,
                kept: 0,
                loose: 2
            }
        );
        assert!(core.splice(2, 1, 0, &row[1..3]));
        row[1].pin = false;
        assert!(core.patch(false, 1, row[1]));
        assert_eq!(
            phantom_core_counts(&core),
            Counts {
                pins: 0,
                kept: 2,
                loose: 2
            }
        );
        core.replace(false, &[]);
        assert_eq!(phantom_core_counts(&core), Counts::default());
    }

    #[test]
    fn agent_and_shell_candidates_follow_live_ownership() {
        let mut core = Browser::default();
        let mut row: Vec<_> = (0..6).map(record).collect();
        row[1].agent = true;
        row[3].shell = true;
        row[4].shell = true;
        core.replace(false, &row);
        core.replace(true, &row);
        assert_eq!(core.front.activity, [1, 3, 4]);
        assert_eq!(core.away.activity, [3, 4]);
        let mut hits = [Hit::default(); 2];
        let count = unsafe { phantom_core_activity(&core, false, false, hits.as_mut_ptr(), 2) };
        assert_eq!(count, 1);
        assert_eq!(hits[0].id, row[1].id);
        assert!(core.splice(6, 1, 2, &[]));
        assert_eq!(core.front.activity, [1, 2]);
        row[3].shell = false;
        assert!(unsafe { phantom_core_patch(&mut core, false, 3, row[3]) });
        assert_eq!(core.front.activity, [2]);
        assert_eq!(core.away.activity, [3, 4]);
        let count = unsafe { phantom_core_activity(&core, true, true, hits.as_mut_ptr(), 2) };
        assert_eq!(count, 2);
        assert!(hits[0].parked && hits[1].parked);
        assert_eq!(hits[1].slot, 4);
    }

    #[test]
    fn shared_positions_track_patches_and_shifted_live_tabs() {
        let mut core = Browser::default();
        let mut row: Vec<_> = (0..6).map(record).collect();
        row[2].shared = true;
        row[5].shared = true;
        core.replace(false, &row);
        assert_eq!(core.shared, [2, 5]);
        core.replace(true, &row);
        row[1].shared = true;
        assert!(core.patch(false, 1, row[1]));
        assert_eq!(core.shared, [1, 2, 5]);
        assert!(core.splice(6, 2, 2, &[]));
        assert_eq!(core.shared, [1, 3]);
        row[5].shared = false;
        assert!(unsafe { phantom_core_patch(&mut core, false, 5, row[5]) });
        assert_eq!(core.shared, [1]);
        assert!(core.splice(4, 2, 0, &row[2..4]));
        assert_eq!(core.shared, [1, 2]);
        core.replace(false, &[]);
        assert!(core.shared.is_empty());
    }

    #[test]
    fn pin_grid_tracks_front_patches_splices_and_pairs_only() {
        use crate::pin_grid::{phantom_core_pin_grid, phantom_core_pin_target};
        let mut core = Browser::default();
        let mut row: Vec<_> = (0..4).map(record).collect();
        row.iter_mut().for_each(|tab| tab.pin = true);
        let pair = Pair {
            first: row[1].id,
            second: row[2].id,
        };
        let cells = |core: &mut Browser| {
            let mut out = [usize::MAX; 6];
            let n = unsafe { phantom_core_pin_grid(core, out.as_mut_ptr(), out.len()) };
            out[..n].to_vec()
        };
        core.replace(false, &row);
        assert_eq!(cells(&mut core), [0, 1, 2, 3]);
        core.splits(false, &[pair]);
        assert_eq!(cells(&mut core), [0, 1, 3]);
        assert_eq!(unsafe { phantom_core_pin_target(&mut core, 1, 0) }, 2);
        assert_eq!(unsafe { phantom_core_pin_target(&mut core, 1, 2) }, 1);
        assert_eq!(unsafe { phantom_core_pin_target(&mut core, -1, 0) }, -1);
        let mut short = [55; 2];
        assert_eq!(
            unsafe { phantom_core_pin_grid(&mut core, short.as_mut_ptr(), short.len()) },
            3
        );
        assert_eq!(short, [55, 55]);
        core.replace(true, &row);
        core.splits(true, &[]);
        row[2].pin = false;
        assert!(core.patch(true, 2, row[2]));
        row[0].touched = 42.0;
        assert!(core.patch(false, 0, row[0]));
        assert!(core.grid.is_some());
        assert!(core.patch(false, 2, row[2]));
        assert_eq!(unsafe { phantom_core_pin_target(&mut core, 1, 0) }, 1);
        let mut extra = record(9);
        extra.slot = 0;
        assert!(core.splice(4, 0, 0, &[extra]));
        assert_eq!(cells(&mut core), [1, 2, 4]);
        row[2].pin = true;
        assert!(unsafe { phantom_core_patch(&mut core, false, 2, row[2]) });
        assert_eq!(cells(&mut core), [1, 2, 4]);
        assert_eq!(unsafe { phantom_core_pin_target(&mut core, 1, 0) }, 3);
        assert!(core.splice(5, 2, 1, &[]));
        assert_eq!(cells(&mut core), [1, 2, 3]);
        core.replace(false, &row);
        assert_eq!(cells(&mut core), [0, 1, 3]);
    }

    #[test]
    fn splicing_round_trips_a_warm_row_including_shifted_touches() {
        for at in 0..=24 {
            let mut core = Browser::default();
            let mut row: Vec<_> = (0..24).map(record).collect();
            core.replace(false, &row);
            let mut extra = record(99);
            extra.slot = at;
            extra.pin = true;
            extra.retained = true;
            assert!(core.splice(row.len(), at, 0, &[extra]));
            assert_eq!(core.counts.boundary(), 1);
            let mut shifted = row[23];
            shifted.touched = 999.0;
            shifted.kept = true;
            shifted.retained = true;
            assert!(unsafe { phantom_core_patch(&mut core, false, 23, shifted) });
            assert_eq!(core.counts.boundary(), 2);
            assert_eq!(core.front.first[&shifted.id], 23 + usize::from(at <= 23));
            let mut hits = [Hit::default(); 25];
            assert_eq!(core.walk(false, &mut hits), 25);
            assert_eq!(hits[0].id, shifted.id);
            assert_eq!(hits[1].id, extra.id);
            assert!(!core.splice(25, at, 0, &[extra]));
            assert!(!core.splice(24, at, 1, &[]));
            assert!(core.splice(25, at, 1, &[]));
            assert_eq!(core.counts.boundary(), 1);
            row[23] = shifted;
            assert_eq!(core.walk(false, &mut hits), 24);
            for (i, hit) in hits[..24].iter().enumerate() {
                assert_eq!((hit.id, hit.slot), (row[23 - i].id, 23 - i));
            }
        }
    }

    #[test]
    fn closing_uses_recent_then_opener_and_neighbors() {
        let mut core = Browser::default();
        let mut row: Vec<_> = (0..7).map(record).collect();
        row[0].retained = true;
        row[2].agent = true;
        row[5].retained = true;
        row[5].asleep = true;
        core.replace(false, &row);
        let mut out = [0; 7];
        for (repeat, mail, expected) in [
            (false, false, vec![6, 4, 1, 0]),
            (true, false, vec![0, 1, 4, 6]),
            (true, true, vec![0, 2, 1, 4, 5, 6]),
        ] {
            let n = core.close_order([3; 16], Some([0; 16]), repeat, mail, &mut out);
            assert_eq!(&out[..n], expected);
        }
        let n = core.close_order([3; 16], Some([5; 16]), true, false, &mut out);
        assert_eq!(&out[..n], &[1, 4, 6]);
    }

    #[test]
    fn session_mru_ignores_missing_and_focused_tabs_but_protects_transient_rows() {
        let mut core = Browser::default();
        core.replace(false, &[record(1), record(2)]);
        core.replace(true, &[record(3)]);
        core.focus = Some([2; 16]);
        let transient = [[4; 16]];
        let mut output = [[0; 16]; 5];
        unsafe {
            phantom_core_unlisted(&mut core, transient.as_ptr(), 1);
            for id in [9, 1, 2, 3, 4, 3, 5] {
                phantom_core_left(&mut core, &[id; 16], 5);
            }
            assert_eq!(
                phantom_core_history(&core, false, output.as_mut_ptr(), 5),
                5
            );
            assert_eq!(output.map(|id| id[0]), [5, 3, 4, 2, 1]);
            assert_eq!(phantom_core_history(&core, true, output.as_mut_ptr(), 5), 3);
            assert_eq!(&output[..3], &[[3; 16], [4; 16], [1; 16]]);
            phantom_core_left(&mut core, std::ptr::null(), 0);
            assert_eq!(
                phantom_core_history(&core, false, output.as_mut_ptr(), 5),
                0
            );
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
        let ids = [[3; 16]];
        core.left = vec![[7; 16]];
        let mut out = [0; 4];
        unsafe {
            assert_eq!(
                phantom_core_near(&core, ids.as_ptr(), 1, out.as_mut_ptr(), 3),
                usize::MAX
            );
            assert_eq!(
                phantom_core_near(&core, ids.as_ptr(), 1, out.as_mut_ptr(), 4),
                4
            );
        }
        assert_eq!(out, [3, 1, 5, 7]);
        // A sleeping recent entry still consumes one of the two places.
        core.left = vec![[2; 16], [6; 16], [7; 16]];
        let n = unsafe { phantom_core_near(&core, ids.as_ptr(), 0, out.as_mut_ptr(), 2) };
        assert_eq!(&out[..n], &[6]);
    }
}
