//! A session checkpoint references row slots and stable IDs only. A tab that
//! followed the user out of its space still belongs in that space's file.
use crate::{read, write, Pair};
use std::collections::HashMap;

type Id = [u8; 16];

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Visit {
    home: Id,
    slot: usize,
}

#[repr(C)]
#[derive(Default, Debug, PartialEq, Clone, Copy)]
pub struct Row {
    space: Id,
    start: usize,
    count: usize,
}

fn routes(
    current: Id,
    pins: Id,
    visits: &[Visit],
    parked: &[Id],
    slots: &mut [usize],
    rows: &mut [Row],
) -> usize {
    let mut used = 0;
    let mut destinations = HashMap::new();
    // Don't allocate a second copy of the local tabs. Count visitors per
    // home, then scatter their slots into adjacent ranges in display order.
    let mut insert = |space: Id| {
        *destinations.entry(space).or_insert_with(|| {
            let i = used;
            used += 1;
            rows[i] = Row {
                space,
                ..Row::default()
            };
            i
        })
    };
    insert(current);
    for visit in visits {
        if visit.home != pins {
            insert(visit.home);
        }
    }
    for &space in parked {
        if space != pins {
            insert(space);
        }
    }
    let mut previous = None;
    rows[0].count = slots.len();
    for visit in visits {
        if visit.slot >= slots.len() || previous.is_some_and(|p| p >= visit.slot) {
            return 0;
        }
        previous = Some(visit.slot);
        rows[0].count -= 1;
        if let Some(&target) = destinations.get(&visit.home) {
            rows[target].count += 1;
        }
    }
    let mut start = 0;
    for row in &mut rows[..used] {
        row.start = start;
        start += row.count;
        row.count = 0;
    }
    let mut visits = visits.iter().peekable();
    for slot in 0..slots.len() {
        let target = if let Some(v) = visits.next_if(|v| v.slot == slot) {
            let Some(&i) = destinations.get(&v.home) else {
                continue;
            };
            i
        } else {
            0
        };
        let row = &mut rows[target];
        slots[row.start + row.count] = slot;
        row.count += 1;
    }
    used
}

/// # Safety
/// Lend disjoint arrays of nvisits visitors, nparked space IDs, count
/// writable slots and 1 + nvisits + nparked writable rows.
#[no_mangle]
pub unsafe extern "C" fn phantom_checkpoint_routes(
    current: IdArg,
    pins: IdArg,
    count: usize,
    visits: *const Visit,
    nvisits: usize,
    parked: *const Id,
    nparked: usize,
    slots: *mut usize,
    rows: *mut Row,
) -> usize {
    let Some(capacity) = nvisits.checked_add(nparked).and_then(|n| n.checked_add(1)) else {
        return 0;
    };
    routes(
        current.0,
        pins.0,
        unsafe { read(visits, nvisits) },
        unsafe { read(parked, nparked) },
        unsafe { write(slots, count) },
        unsafe { write(rows, capacity) },
    )
}

#[repr(C)]
pub struct IdArg(Id);

#[repr(C)]
#[derive(Default, Copy, Clone)]
pub struct Tab {
    pinned: bool,
    kept: bool,
    everywhere: bool,
    has_key: bool,
    listed: bool,
    mail_agent: bool,
    include: bool,
    clear_key: bool,
    new_key: bool,
    mirror: bool,
}

fn classify(tabs: &mut [Tab], shared: bool, mirrors: bool) -> bool {
    let mut pins = false;
    for tab in tabs {
        pins |= tab.everywhere;
        // Only a loose tab shared across windows today keeps its list key.
        tab.clear_key = !shared && tab.has_key && !tab.kept && !tab.pinned && !tab.listed;
        tab.include = !tab.mail_agent && if shared { tab.pinned } else { !tab.everywhere };
        tab.listed &= tab.include && !shared;
        tab.mirror = mirrors && tab.listed;
        tab.new_key = tab.mirror && !tab.has_key;
    }
    pins
}

/// # Safety
/// Lend count exclusive snapshots. URL and private-tab eligibility remain
/// enforced by the host before constructing any saved entry.
#[no_mangle]
pub unsafe extern "C" fn phantom_checkpoint_row(
    tabs: *mut Tab,
    count: usize,
    shared: bool,
    mirrors: bool,
) -> bool {
    classify(unsafe { write(tabs, count) }, shared, mirrors)
}

#[repr(C)]
#[derive(Default, Debug, PartialEq, Clone, Copy)]
pub struct SavedPair {
    slot: usize,
    first: usize,
    second: usize,
}

#[repr(C)]
#[derive(Debug, PartialEq)]
pub struct Positions {
    pairs: usize,
    front: isize,
}

fn positions(ids: &[Id], pairs: &[Pair], active: Option<Id>, out: &mut [SavedPair]) -> Positions {
    if pairs.is_empty() {
        return Positions {
            pairs: 0,
            front: active
                .and_then(|id| ids.iter().position(|&x| x == id))
                .map_or(-1, |i| i as isize),
        };
    }
    let mut index = HashMap::with_capacity(ids.len());
    for (i, &id) in ids.iter().enumerate() {
        index.entry(id).or_insert(i);
    }
    let mut kept = 0;
    for (slot, pair) in pairs.iter().enumerate() {
        if let (Some(&first), Some(&second)) = (index.get(&pair.first), index.get(&pair.second)) {
            out[kept] = SavedPair {
                slot,
                first,
                second,
            };
            kept += 1;
        }
    }
    Positions {
        pairs: kept,
        front: active
            .and_then(|id| index.get(&id))
            .map_or(-1, |&i| i as isize),
    }
}

/// # Safety
/// Lend count admitted IDs, npairs splits and npairs exclusive output slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_checkpoint_positions(
    ids: *const Id,
    count: usize,
    pairs: *const Pair,
    npairs: usize,
    active: IdArg,
    selected: bool,
    out: *mut SavedPair,
) -> Positions {
    positions(
        unsafe { read(ids, count) },
        unsafe { read(pairs, npairs) },
        selected.then_some(active.0),
        unsafe { write(out, npairs) },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: Id = [1; 16];
    const PINS: Id = [2; 16];
    const A: Id = [3; 16];
    const B: Id = [4; 16];
    const C: Id = [5; 16];

    #[test]
    fn full_save_merges_visitors_before_writing_each_home_once() {
        let visits = [
            Visit { slot: 0, home: A },
            Visit { slot: 1, home: B },
            Visit { slot: 3, home: A },
            Visit {
                slot: 4,
                home: HERE,
            },
        ];
        let mut slots = [0; 6];
        let mut rows = [Row::default(); 10];
        for (aside, expected) in [
            (&[][..], vec![HERE, A, B]),
            (&[C, B, PINS, HERE, A][..], vec![HERE, A, B, C]),
        ] {
            let n = routes(HERE, PINS, &visits, aside, &mut slots, &mut rows);
            assert_eq!(
                rows[..n].iter().map(|r| r.space).collect::<Vec<_>>(),
                expected
            );
            assert_eq!(slots, [2, 4, 5, 0, 3, 1]);
            assert_eq!((rows[0].start, rows[0].count), (0, 3));
            assert_eq!((rows[1].start, rows[1].count), (3, 2));
            assert_eq!((rows[2].start, rows[2].count), (5, 1));
            if n == 4 {
                assert_eq!((rows[3].start, rows[3].count), (6, 0));
            }
        }
    }

    #[test]
    fn empty_rows_and_bad_slots_cannot_copy_another_spaces_tabs() {
        let mut out = [Row::default(); 3];
        assert_eq!(routes(HERE, PINS, &[], &[PINS, A], &mut [], &mut out), 2);
        assert_eq!((out[0].space, out[1].space), (HERE, A));
        let visit = Visit { slot: 0, home: A };
        assert_eq!(routes(HERE, PINS, &[visit], &[], &mut [], &mut out), 0);
        assert_eq!(
            routes(HERE, PINS, &[visit, visit], &[], &mut [0; 2], &mut out),
            0
        );
        let pin = Visit {
            slot: 1,
            home: PINS,
        };
        let mut slots = [0; 3];
        assert_eq!(routes(HERE, PINS, &[pin], &[], &mut slots, &mut out), 1);
        assert_eq!(out[0].count, 2);
        assert_eq!(slots[..2], [0, 2]);
    }

    #[test]
    fn list_keys_do_not_promote_ordinary_tabs_into_shared_pins() {
        let row = [
            Tab {
                pinned: true,
                everywhere: true,
                ..Tab::default()
            },
            Tab {
                kept: true,
                listed: true,
                ..Tab::default()
            },
            Tab {
                has_key: true,
                ..Tab::default()
            },
            Tab {
                has_key: true,
                listed: true,
                ..Tab::default()
            },
            Tab {
                mail_agent: true,
                listed: true,
                ..Tab::default()
            },
        ];
        let mut local = row;
        assert!(classify(&mut local, false, true));
        assert!(!local[0].include);
        assert!(local[1].new_key && local[1].mirror && local[1].include);
        assert!(local[2].clear_key && !local[2].mirror);
        assert!(local[3].mirror && !local[3].clear_key && !local[3].new_key);
        assert!(!local[4].include && !local[4].new_key);
        let mut shared = row;
        classify(&mut shared, true, false);
        assert!(shared[0].include);
        assert!(shared[1..]
            .iter()
            .all(|t| !t.include && !t.clear_key && !t.listed));
    }

    #[test]
    fn positions_keep_pair_order_and_only_reference_admitted_ids() {
        let pairs = [
            Pair {
                first: A,
                second: C,
            },
            Pair {
                first: B,
                second: A,
            },
        ];
        let mut out = [SavedPair::default(); 2];
        let ids = [A, HERE, B, A];
        let plan = positions(&ids, &pairs, Some(C), &mut out);
        assert_eq!(
            plan,
            Positions {
                pairs: 1,
                front: -1
            }
        );
        assert_eq!(
            out[0],
            SavedPair {
                slot: 1,
                first: 2,
                second: 0
            }
        );
        assert_eq!(positions(&ids, &pairs, Some(A), &mut out).front, 0);
        assert_eq!(positions(&ids, &[], Some(B), &mut []).front, 2);
        assert_eq!(positions(&ids, &[], None, &mut []).front, -1);
    }
}
