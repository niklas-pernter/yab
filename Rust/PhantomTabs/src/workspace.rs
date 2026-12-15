//! Layout and session operations use identifiers only. Swift filters out
//! private, closed or inaccessible tabs before requesting a mapping.
use super::{compact, read, write, Pair};
use std::collections::{HashMap, HashSet};
type Id = [u8; 16];

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Link {
    id: Id,
    parent: Id,
    linked: bool,
}

/// # Safety
/// The input must cover count initialized links.
#[no_mangle]
pub unsafe extern "C" fn phantom_landing(
    row: *const Link,
    count: usize,
    source: usize,
    top: usize,
    paired: bool,
) -> usize {
    let row = unsafe { read(row, count) };
    landing(count, source, top, paired, |i| {
        let item = row[i];
        (item.id, item.linked.then_some(item.parent))
    })
}

// The cold path reads an array of links. An indexed window already owns
// these values, so it only has to walk the contiguous descendant run.
pub(super) fn landing(
    count: usize,
    source: usize,
    top: usize,
    paired: bool,
    link: impl Fn(usize) -> (Id, Option<Id>),
) -> usize {
    let top = top.min(count);
    if source >= count {
        return top;
    }
    let from = link(source).0;
    let mut at = if source < top {
        top
    } else {
        (source + 1 + usize::from(paired)).min(count)
    };
    let mut descendants = HashSet::new();
    while at < count {
        let (id, parent) = link(at);
        let Some(parent) = parent else { break };
        if parent != from && !descendants.contains(&parent) {
            break;
        }
        descendants.insert(id);
        at += 1;
    }
    at
}

/// Resolve many positions against one row. In extension listings the
/// earliest offered copy wins. A missing session partner stays absent.
/// # Safety
/// The row and keys must cover count and nkeys IDs. The disjoint output
/// must cover nkeys initialized signed integers.
#[no_mangle]
pub unsafe extern "C" fn phantom_positions(
    row: *const Id,
    count: usize,
    keys: *const Id,
    nkeys: usize,
    slots: *mut isize,
) {
    let row = unsafe { read(row, count) };
    let keys = unsafe { read(keys, nkeys) };
    let slots = unsafe { write(slots, nkeys) };
    let mut index = HashMap::with_capacity(count);
    for (i, id) in row.iter().enumerate() {
        index.entry(id).or_insert(i as isize);
    }
    for (slot, key) in slots.iter_mut().zip(keys) {
        *slot = index.get(key).copied().unwrap_or(-1);
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Member {
    order: usize,
    more: usize,
    kept: bool,
    shown: bool,
    listed: bool,
}

/// # Safety
/// The caller lends count initialized, exclusive records.
#[no_mangle]
pub unsafe extern "C" fn phantom_folder(
    row: *mut Member,
    count: usize,
    limit: usize,
    open: bool,
    sealed: bool,
    carried: bool,
    folding: bool,
) -> usize {
    let row = unsafe { write(row, count) };
    let mut visible = 0;
    let mut last = None;
    for (i, m) in row.iter_mut().enumerate() {
        m.shown = !sealed && !carried && (m.kept || open && i < limit);
        m.listed = m.shown || !sealed && folding;
        m.order = if m.shown { visible } else { 0 };
        m.more = 0;
        if m.shown {
            visible += 1;
            last = Some(i);
        }
    }
    if let Some(i) = last.filter(|_| open) {
        row[i].more = count - visible;
    }
    count - visible
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Split {
    pair: Pair,
    share: f64,
    slot: usize,
}

/// Only the first valid split can claim a given restored tab.
/// # Safety
/// The caller lends count initialized, exclusive split records.
#[no_mangle]
pub unsafe extern "C" fn phantom_restore(
    rows: *mut Split,
    count: usize,
    least: f64,
    most: f64,
) -> usize {
    let rows = unsafe { write(rows, count) };
    let mut used = HashSet::new();
    let kept = compact(rows, |s| {
        let Pair {
            first: a,
            second: b,
        } = s.pair;
        if a == b || !s.share.is_finite() || used.contains(&a) || used.contains(&b) {
            return false;
        }
        used.insert(a);
        used.insert(b);
        true
    });
    for s in kept.iter_mut() {
        s.share = s.share.max(least).min(most);
    }
    kept.len()
}

// Swift supplies normalized address keys in a single borrowed arena.
// Compare the entire key, so a hash collision never marks a duplicate.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Key {
    start: usize,
    length: usize,
    first: usize,
    eligible: bool,
}

/// # Safety
/// The input covers size bytes and the disjoint output count initialized keys.
#[no_mangle]
pub unsafe extern "C" fn phantom_groups(
    bytes: *const u8,
    size: usize,
    keys: *mut Key,
    count: usize,
) {
    let data = unsafe { read(bytes, size) };
    let rows = unsafe { write(keys, count) };
    let mut seen = HashMap::with_capacity(count);
    for (i, k) in rows.iter().enumerate().filter(|(_, k)| k.eligible) {
        if let Some(key) = data.get(k.start..k.start.saturating_add(k.length)) {
            seen.entry(key).or_insert(i);
        }
    }
    for k in rows {
        k.first = data
            .get(k.start..k.start.saturating_add(k.length))
            .and_then(|key| seen.get(key))
            .copied()
            .unwrap_or(count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn children_follow_the_split_and_stop_before_an_unrelated_tab() {
        let mut row = [Link::default(); 7];
        for (i, l) in row.iter_mut().enumerate() {
            l.id = [i as u8; 16];
        }
        for (child, parent) in [(3, 1), (4, 3), (5, 1)] {
            row[child].linked = true;
            row[child].parent = [parent; 16];
        }
        let land = |source, top, pair| unsafe {
            phantom_landing(row.as_ptr(), row.len(), source, top, pair)
        };
        assert_eq!(land(1, 0, true), 6);
        assert_eq!(land(1, 0, false), 2);
        assert_eq!(land(1, 3, false), 6);
        assert_eq!(land(10, 3, false), 3);
    }

    #[test]
    fn missing_and_mirrored_tabs_are_distinct() {
        let ids = [[0; 16], [2; 16], [0; 16], [3; 16]];
        let keys = [[3; 16], [1; 16], [0; 16]];
        let mut slots = [0; 3];
        unsafe {
            phantom_positions(
                ids.as_ptr(),
                ids.len(),
                keys.as_ptr(),
                keys.len(),
                slots.as_mut_ptr(),
            )
        };
        assert_eq!(slots, [3, -1, 0]);
    }

    #[test]
    fn sealed_folders_do_not_expose_active_or_asking_tabs() {
        let mut row = [Member::default(); 8];
        row[6].kept = true;
        let plan = |members: &mut [Member; 8], open, sealed, carried, folding| unsafe {
            phantom_folder(
                members.as_mut_ptr(),
                members.len(),
                2,
                open,
                sealed,
                carried,
                folding,
            )
        };
        assert_eq!(plan(&mut row, true, false, false, false), 5);
        assert_eq!(row[6].order, 2);
        assert_eq!(row[6].more, 5);
        assert_eq!(plan(&mut row, false, false, false, true), 7);
        assert!(row.iter().all(|m| m.listed && m.more == 0));
        assert_eq!(plan(&mut row, true, true, false, true), 8);
        assert!(row.iter().all(|m| !m.listed && !m.shown));
        assert_eq!(plan(&mut row, true, false, true, false), 8);
    }

    #[test]
    fn failed_splits_do_not_claim_either_half() {
        let make = |a, b, share| Split {
            pair: Pair {
                first: [a; 16],
                second: [b; 16],
            },
            share,
            slot: 0,
        };
        let mut row = [
            make(0, 0, 0.5),
            make(0, 1, f64::NAN),
            make(0, 2, 1.),
            make(0, 1, 0.4),
            make(1, 3, -1.),
        ];
        let n = unsafe { phantom_restore(row.as_mut_ptr(), row.len(), 0.25, 0.75) };
        assert_eq!(n, 2);
        assert_eq!(row[0].share, 0.75);
        assert_eq!(row[1].share, 0.25);
        assert_eq!(row[1].pair.first, [1; 16]);
    }

    #[test]
    fn group_by_full_key_and_only_eligible_leaders() {
        let data = b"abcabcabd";
        let make = |start, eligible| Key {
            start,
            length: 3,
            eligible,
            first: 0,
        };
        let mut keys = [
            make(0, false),
            make(3, true),
            make(6, true),
            make(0, true),
            make(usize::MAX, true),
        ];
        unsafe { phantom_groups(data.as_ptr(), data.len(), keys.as_mut_ptr(), keys.len()) };
        assert_eq!(keys.map(|k| k.first), [1, 1, 2, 1, 5]);
    }
}
