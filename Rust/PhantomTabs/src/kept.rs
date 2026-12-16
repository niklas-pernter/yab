//! Live reconciliation for KeptEverywhere. A list key identifies a shared
//! entry, while the per-window tab ID identifies the front page and splits.
use super::{read, write, Pair};
use std::collections::{HashMap, HashSet};

type Id = [u8; 16];
const KEEP: u8 = 0;
const DISCARD: u8 = 1;
const DEMOTE: u8 = 2;
const CLOSE: u8 = 3;
const DETACH: u8 = 4;

#[repr(C)]
#[derive(Default)]
pub struct Tab {
    id: Id,
    key: Id,
    listed: bool,
    shared: bool,
    pinned: bool,
    kept: bool,
    asleep: bool,
    front: bool,
    mirrored: bool,
    action: u8,
}

impl Tab {
    fn idle(&self, paired: &HashSet<Id>) -> bool {
        self.asleep && !self.front && !paired.contains(&self.id)
    }
}

#[repr(C)]
#[derive(Default)]
pub struct Entry {
    key: Id,
    identified: bool,
    canonical: bool,
    pinned: bool,
    kept: bool,
    reuse: isize,
    restore: bool,
}

#[repr(C)]
#[derive(Default)]
pub struct Plan {
    count: usize,
    clear_front: bool,
}

fn partners(pairs: &[Pair]) -> HashSet<Id> {
    pairs.iter().flat_map(|p| [p.first, p.second]).collect()
}

fn follow(
    row: &mut [Tab],
    list: &mut [Entry],
    pairs: &[Pair],
    today: bool,
    order: &mut [usize],
    keep_pairs: &mut [bool],
) -> Plan {
    let mut available = HashMap::with_capacity(row.len().min(list.len()));
    let mut reused = vec![false; row.len()];
    for (slot, tab) in row.iter().enumerate().filter(|(_, tab)| tab.listed) {
        available.entry(tab.key).or_insert(slot);
    }
    // Consume the first matching local tab at most once. A second copy
    // of the same list key gets its own page, just as a new key does.
    for entry in list.iter_mut() {
        entry.reuse = -1;
        entry.restore = false;
        if entry.identified && entry.canonical {
            if let Some(slot) = available.remove(&entry.key) {
                reused[slot] = true;
                entry.reuse = slot as isize;
                let tab = &row[slot];
                entry.restore = today && !entry.pinned && !entry.kept && tab.asleep && !tab.front;
            }
        }
    }

    let paired = partners(pairs);
    let mut closed = HashSet::new();
    let mut clear_front = false;
    for (tab, used) in row.iter_mut().zip(reused) {
        tab.action = if !tab.listed || used {
            KEEP
        } else if tab.idle(&paired) {
            DISCARD
        } else if today {
            clear_front |= tab.front;
            closed.insert(tab.id);
            CLOSE
        } else {
            DEMOTE
        };
    }
    for (pair, keep) in pairs.iter().zip(keep_pairs) {
        *keep = !closed.contains(&pair.first) && !closed.contains(&pair.second);
    }

    // Seven stable sections. The host creates tabs in list order before
    // applying the permutation, skipping a failed copy only at its slot.
    let rest = |predicate: fn(&Tab) -> bool| {
        row.iter()
            .enumerate()
            .filter_map(move |(i, t)| (!t.listed && !t.shared && predicate(t)).then_some(i))
    };
    let offset = row.len();
    let incoming = |pinned| {
        list.iter()
            .enumerate()
            .filter_map(move |(i, e)| (e.identified && e.pinned == pinned).then_some(offset + i))
    };
    let shared = row
        .iter()
        .enumerate()
        .filter_map(|(i, t)| (!t.listed && t.shared).then_some(i));
    let demoted = row
        .iter()
        .enumerate()
        .filter_map(|(i, t)| (t.action == DEMOTE).then_some(i));
    let indices = shared
        .chain(incoming(true))
        .chain(rest(|t| t.pinned))
        .chain(incoming(false))
        .chain(rest(|t| !t.pinned && t.kept))
        .chain(demoted)
        .chain(rest(|t| !t.pinned && !t.kept));
    let mut count = 0;
    for slot in indices {
        order[count] = slot;
        count += 1;
    }
    Plan { count, clear_front }
}

fn own_today(row: &mut [Tab], pairs: &[Pair], order: &mut [usize]) -> usize {
    let paired = partners(pairs);
    let mut count = 0;
    for (i, tab) in row.iter_mut().enumerate() {
        tab.action = if !tab.mirrored || tab.pinned || tab.kept || tab.shared {
            KEEP
        } else if tab.idle(&paired) {
            DISCARD
        } else {
            DETACH
        };
        if tab.action != DISCARD {
            order[count] = i;
            count += 1;
        }
    }
    count
}

/// # Safety
/// Supply distinct mutable arrays of count tabs, entries incoming records,
/// count + entries order slots and npairs flags, plus npairs readable splits.
#[no_mangle]
pub unsafe extern "C" fn phantom_follow_kept(
    row: *mut Tab,
    count: usize,
    list: *mut Entry,
    entries: usize,
    pairs: *const Pair,
    npairs: usize,
    today: bool,
    order: *mut usize,
    keep_pairs: *mut bool,
) -> Plan {
    let Some(capacity) = count.checked_add(entries) else {
        return Plan::default();
    };
    unsafe {
        follow(
            write(row, count),
            write(list, entries),
            read(pairs, npairs),
            today,
            write(order, capacity),
            write(keep_pairs, npairs),
        )
    }
}

/// # Safety
/// Supply count tabs, count output slots and npairs readable splits in disjoint buffers.
#[no_mangle]
pub unsafe extern "C" fn phantom_keep_own_today(
    row: *mut Tab,
    count: usize,
    pairs: *const Pair,
    npairs: usize,
    order: *mut usize,
) -> usize {
    unsafe { own_today(write(row, count), read(pairs, npairs), write(order, count)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(n: u8) -> Tab {
        Tab {
            id: [n; 16],
            key: [n + 20; 16],
            listed: true,
            asleep: true,
            ..Tab::default()
        }
    }

    fn entry(n: u8) -> Entry {
        Entry {
            key: [n + 20; 16],
            identified: true,
            canonical: true,
            ..Entry::default()
        }
    }

    #[test]
    fn first_matching_tab_is_reused_once_and_an_unkeyed_record_is_skipped() {
        let mut row = [local(0), local(0), local(1), local(2)];
        row[1].id = [5; 16];
        row[2].front = true;
        let mut list = [entry(0), entry(0), entry(1), entry(2), Entry::default()];
        list[3].canonical = false;
        let mut out = [0; 9];
        let result = follow(&mut row, &mut list, &[], true, &mut out, &mut []);
        assert_eq!(&out[..result.count], [4, 5, 6, 7]);
        assert!(list[0].restore);
        assert!(!list[2].restore);
        assert_eq!(list.map(|e| e.reuse), [0, -1, 2, -1, -1]);
        assert_eq!(row.map(|t| t.action), [KEEP, DISCARD, KEEP, DISCARD]);
    }

    #[test]
    fn stable_sections_include_private_pins_and_demoted_pages_before_loose_tabs() {
        let mut row = [0, 1, 2, 3, 4, 5, 6, 7].map(local);
        for i in [1, 2, 3, 4] {
            row[i].listed = false;
        }
        row[2].kept = true;
        row[3].pinned = true;
        row[4].shared = true;
        row[5].asleep = false;
        row[6].front = true;
        let mut list = [entry(0), entry(8), entry(9)];
        list[1].pinned = true;
        let mut out = [0; 11];
        let result = follow(&mut row, &mut list, &[], false, &mut out, &mut []);
        assert_eq!(&out[..result.count], [4, 9, 3, 8, 10, 2, 5, 6, 1]);
        assert_eq!(row[5].action, DEMOTE);
        assert_eq!(row[6].action, DEMOTE);
        assert_eq!(row[7].action, DISCARD);
        assert!(!result.clear_front);
        assert!(!list[0].restore);
    }

    #[test]
    fn shared_close_clears_affected_splits_and_front_only() {
        let mut row = [0, 1, 2, 3, 4].map(local);
        row[0].front = true;
        let pairs = [
            Pair {
                first: [1; 16],
                second: [2; 16],
            },
            Pair {
                first: [3; 16],
                second: [4; 16],
            },
        ];
        let mut kept = [false; 2];
        let mut list = [entry(2), entry(3), entry(4)];
        let result = follow(&mut row, &mut list, &pairs, true, &mut [0; 8], &mut kept);
        assert_eq!(kept, [false, true]);
        assert!(result.clear_front);
        assert_eq!(row.map(|t| t.action), [CLOSE, CLOSE, KEEP, KEEP, KEEP]);
    }

    #[test]
    fn disabling_sharing_removes_only_sleeping_unselected_unpaired_copies() {
        let mut row = [0, 1, 2, 3, 4, 5, 6, 7].map(local);
        for tab in &mut row[..7] {
            tab.mirrored = true;
        }
        row[0].pinned = true;
        row[1].kept = true;
        row[2].shared = true;
        row[3].front = true;
        row[4].asleep = false;
        let mut out = [0; 8];
        let n = own_today(
            &mut row,
            &[Pair {
                first: [5; 16],
                second: [3; 16],
            }],
            &mut out,
        );
        assert_eq!(&out[..n], [0, 1, 2, 3, 4, 5, 7]);
        assert_eq!(
            row.map(|t| t.action),
            [KEEP, KEEP, KEEP, DETACH, DETACH, DETACH, DISCARD, KEEP]
        );
    }
}
