//! Operations over a single window snapshot. Return slots, never UI handles.
use super::{read, write, Pair};
use std::collections::{HashMap, HashSet};

type Id = [u8; 16];

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Repair {
    pub slot: usize,
    pub reversed: bool,
}

#[repr(C)]
#[derive(Default)]
pub struct ResultRow {
    pub kept: usize,
    pub changed: bool,
    pub valid: bool,
}

// Moving a later half directly behind its earlier half can't change the
// relative order of any other disjoint pair. Record all moves before emitting
// the row. Ambiguous snapshots go back to the host's sequential repair.
fn repair(row: &[Id], pairs: &[Pair], kept: &mut [Repair], order: &mut [usize]) -> ResultRow {
    let positions: HashMap<_, _> = row.iter().enumerate().map(|(i, &id)| (id, i)).collect();
    if positions.len() != row.len() {
        return ResultRow::default();
    }
    let mut links = vec![None; row.len()];
    let mut result = ResultRow {
        valid: true,
        ..Default::default()
    };
    for (slot, pair) in pairs.iter().enumerate() {
        let (Some(&a), Some(&b)) = (positions.get(&pair.first), positions.get(&pair.second)) else {
            continue;
        };
        if a == b || links[a].is_some() || links[b].is_some() {
            return ResultRow::default();
        }
        kept[result.kept] = Repair {
            slot,
            reversed: a > b,
        };
        result.kept += 1;
        result.changed |= a.abs_diff(b) != 1;
        links[a] = Some(b);
        links[b] = Some(a);
    }
    if result.changed {
        let mut out = 0;
        for (i, link) in links.into_iter().enumerate() {
            if link.is_some_and(|mate| mate < i) {
                continue;
            }
            order[out] = i;
            out += 1;
            if let Some(mate) = link {
                order[out] = mate;
                out += 1;
            }
        }
    }
    result
}

/// # Safety
/// Lend count IDs, npairs pairs, npairs writable repairs, and count writable
/// slots. All output buffers must be exclusive.
#[no_mangle]
pub unsafe extern "C" fn phantom_repair(
    row: *const Id,
    count: usize,
    pairs: *const Pair,
    npairs: usize,
    kept: *mut Repair,
    order: *mut usize,
) -> ResultRow {
    unsafe {
        repair(
            read(row, count),
            read(pairs, npairs),
            write(kept, npairs),
            write(order, count),
        )
    }
}

// Dragging a split measures the destination as if only the selected half
// were removed. Its partner can consume one of the positions before it.
fn movement(row: &[Id], held: Id, mate: Id, target: usize, order: &mut [usize]) -> bool {
    let Some(from) = row.iter().position(|&id| id == held) else {
        return false;
    };
    let other = if held == mate {
        None
    } else {
        row.iter().position(|&id| id == mate)
    };
    let mut at = target.min(row.len() - 1);
    if other.is_some_and(|i| i - usize::from(i > from) < at) {
        at -= 1;
    }
    let a = from.min(other.unwrap_or(from));
    let b = from.max(other.unwrap_or(from));
    if at == a && b <= a + 1 {
        return false;
    }
    let mut out = 0;
    for slot in 0..row.len() {
        if slot == a || slot == b {
            continue;
        }
        if out == at {
            out += 1 + usize::from(other.is_some());
        }
        order[out] = slot;
        out += 1;
    }
    order[at] = a;
    if other.is_some() {
        order[at + 1] = b;
    }
    true
}

/// # Safety
/// Lend count readable IDs and count disjoint, writable slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_move(
    row: *const Id,
    count: usize,
    drag: Pair,
    target: usize,
    order: *mut usize,
) -> bool {
    unsafe {
        movement(
            read(row, count),
            drag.first,
            drag.second,
            target,
            write(order, count),
        )
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RowTab {
    pub id: Id,
    pub pin: bool,
}

fn arrange(row: &[RowTab], requested: &[Id], order: &mut [usize]) -> bool {
    let mut loose = HashMap::with_capacity(requested.len());
    let mut pins = 0;
    for (i, tab) in row.iter().enumerate() {
        if tab.pin {
            order[pins] = i;
            pins += 1;
        } else if loose.insert(tab.id, i).is_some() {
            return false;
        }
    }
    if loose.len() != requested.len() {
        return false;
    }
    for (dst, id) in order[pins..].iter_mut().zip(requested) {
        // Consuming an entry rejects a repeated ID before it can replace a tab.
        let Some(slot) = loose.remove(id) else {
            return false;
        };
        *dst = slot;
    }
    true
}

/// # Safety
/// Lend count tabs and nrequested IDs and an exclusive output of count slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_arrange(
    row: *const RowTab,
    count: usize,
    requested: *const Id,
    nrequested: usize,
    order: *mut usize,
) -> bool {
    unsafe {
        arrange(
            read(row, count),
            read(requested, nrequested),
            write(order, count),
        )
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CloseTab {
    id: Id,
    retained: bool,
    sealed: bool,
    agent: bool,
    close: bool,
    rest: bool,
}

// A close has two phases. Decide focus first, then plan removals against
// the row after selection, which can have changed under the caller.
fn closing(row: &mut [CloseTab], selected: &[Id], mail: bool) -> usize {
    let wanted: HashSet<_> = selected.iter().copied().collect();
    let mut after = None;
    let mut last_loose = None;
    let mut last_staying = None;
    for (i, tab) in row.iter_mut().enumerate() {
        let chosen = !tab.sealed && wanted.contains(&tab.id);
        tab.close = chosen && !tab.retained;
        tab.rest = chosen && tab.retained;
        if chosen {
            after = None;
        } else if !tab.sealed {
            if mail {
                last_staying = Some(i);
            }
            if !tab.retained && !tab.agent {
                after.get_or_insert(i);
                last_loose = Some(i);
            }
        }
    }
    after.or(last_loose).or(last_staying).unwrap_or(row.len())
}

/// # Safety
/// Lend count exclusive tabs and nselected disjoint, readable IDs.
#[no_mangle]
pub unsafe extern "C" fn phantom_close(
    row: *mut CloseTab,
    count: usize,
    selected: *const Id,
    nselected: usize,
    mail: bool,
) -> usize {
    unsafe { closing(write(row, count), read(selected, nselected), mail) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_moves_exhaustively_match_sequential_insertion() {
        for n in 1..=9 {
            let row: Vec<Id> = (0..n).map(|i| [i as u8; 16]).collect();
            for &held in &row {
                for &mate in row.iter().chain([&[255; 16]]) {
                    for target in 0..=n + 1 {
                        let mut expected: Vec<_> = (0..n).filter(|&i| row[i] != held).collect();
                        let before = expected
                            .iter()
                            .take(target)
                            .filter(|&&i| row[i] != mate)
                            .count();
                        expected.retain(|&i| row[i] != mate);
                        expected.splice(
                            before..before,
                            (0..n).filter(|&i| row[i] == held || row[i] == mate),
                        );
                        let mut actual: Vec<_> = (0..n).collect();
                        let changed = movement(&row, held, mate, target, &mut actual);
                        assert_eq!(actual, expected);
                        assert_eq!(changed, !expected.is_sorted());
                    }
                }
            }
        }
    }

    #[test]
    fn crossed_pairs_and_missing_halves() {
        let row = [[0; 16], [1; 16], [2; 16], [3; 16], [4; 16]];
        let pair = |i, j| Pair {
            first: [i; 16],
            second: [j; 16],
        };
        let mut order = [0; 5];
        let mut kept = [Repair {
            slot: 0,
            reversed: false,
        }; 3];
        let result = repair(
            &row,
            &[pair(8, 0), pair(3, 0), pair(1, 4)],
            &mut kept,
            &mut order,
        );
        assert!(result.valid && result.changed);
        assert_eq!(result.kept, 2);
        assert_eq!(order, [0, 3, 1, 4, 2]);
        assert_eq!(kept[0].slot, 1);
        assert!(kept[0].reversed && !kept[1].reversed);
        assert!(!repair(&row, &[pair(0, 1), pair(0, 4)], &mut kept, &mut order).valid);
        assert!(!repair(&row, &[pair(0, 0)], &mut kept, &mut order).valid);
        assert!(!repair(&row, &[pair(1, 0)], &mut kept, &mut order).changed);
    }

    #[test]
    fn only_permutations_can_replace_the_row() {
        let ids = [[0; 16], [1; 16], [2; 16]];
        let row = ids.map(|id| RowTab {
            id,
            pin: id == ids[1],
        });
        let mut out = [0; 3];
        assert!(arrange(&row, &[ids[2], ids[0]], &mut out));
        assert_eq!(out, [1, 2, 0]);
        for bad in [[0, 0], [2, 1], [1, 2], [2, 3]] {
            assert!(!arrange(&row, &bad.map(|i| [i; 16]), &mut out));
        }
        assert!(!arrange(&row, &ids[1..2], &mut out));
    }

    #[test]
    fn closing_skips_sealed_and_lands_after_the_last_selected_tab() {
        let mut row = [0u8, 1, 2, 3, 4, 5, 6].map(|i| CloseTab {
            id: [i; 16],
            retained: i == 0,
            sealed: i == 4,
            agent: i == 5,
            ..Default::default()
        });
        let mut selected = vec![[0; 16], [1; 16], [3; 16], [4; 16]];
        assert_eq!(closing(&mut row, &selected, false), 6);
        assert!(row[0].rest && !row[0].close);
        assert!(row[3].close && !row[3].rest);
        assert!(!row[4].close && !row[4].rest);
        selected.push([6; 16]);
        assert_eq!(closing(&mut row, &selected, false), 2);
        selected.push([2; 16]);
        assert_eq!(closing(&mut row, &selected, false), row.len());
        assert_eq!(closing(&mut row, &selected, true), 5);
    }
}
