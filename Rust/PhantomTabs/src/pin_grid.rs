//! The grid is a projection of the live row. A split occupies two row
//! slots and one cell only while both pins belong to this window.
use super::{browser::Browser, read, write, Pair};
use std::collections::{HashMap, HashSet};

type Id = [u8; 16];

struct Cell {
    slot: usize,
    paired: bool,
}

pub(super) struct Grid(Vec<Cell>);

impl Grid {
    pub(super) fn new(
        row: impl Iterator<Item = (Id, bool)> + Clone,
        groups: &HashMap<Id, Id>,
        pinned: impl Fn(&Id) -> bool,
    ) -> Self {
        let pins = row
            .enumerate()
            .filter_map(|(i, (id, pin))| pin.then_some((i, id)));
        let mut paired = HashSet::new();
        if !groups.is_empty() {
            for (_, id) in pins.clone() {
                if let Some(first) = groups.get(&id) {
                    if *first != id && pinned(first) {
                        paired.insert(*first);
                    }
                }
            }
        }
        Self(
            pins.filter_map(|(slot, id)| {
                let first = groups.get(&id).unwrap_or(&id);
                let paired = !paired.is_empty() && paired.contains(first);
                (!paired || *first == id).then_some(Cell { slot, paired })
            })
            .collect(),
        )
    }

    fn target(&self, cell: isize, from: isize) -> isize {
        let Some(item) = self.0.get(cell as usize) else {
            return cell;
        };
        (item.slot + usize::from(cell > from && item.paired)) as isize
    }
}

/// # Safety
/// A live, exclusive window with capacity writable slots. A short buffer
/// is left untouched and the caller can retry with the returned size.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_pin_grid(
    core: *mut Browser,
    slots: *mut usize,
    capacity: usize,
) -> usize {
    let cells = &unsafe { &mut *core }.pin_grid().0;
    if capacity >= cells.len() {
        for (slot, cell) in unsafe { write(slots, cells.len()) }.iter_mut().zip(cells) {
            *slot = cell.slot;
        }
    }
    cells.len()
}

/// # Safety
/// The window must be live and exclusively borrowed for this call.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_pin_target(
    core: *mut Browser,
    cell: isize,
    from: isize,
) -> isize {
    unsafe { &mut *core }.pin_grid().target(cell, from)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Placement {
    first: usize,
    second: usize,
    shared_end: usize,
    cell: isize,
    has_cell: bool,
    pin: bool,
    shared: bool,
    shows_shared: bool,
}

fn place(core: &mut Browser, p: Placement, order: &mut [usize]) -> bool {
    let count = order.len();
    if p.first == p.second
        || p.first >= count
        || p.second >= count
        || core.pin_row().0.len() != count
    {
        return false;
    }
    // The destination cell refers to the grid before removing the two
    // moving slots. Dragging onto the pair itself means the pin tail.
    let target = if p.pin && p.has_cell {
        core.pin_grid().0.get(p.cell as usize).map(|cell| cell.slot)
    } else {
        None
    };
    let (row, kept_end) = core.pin_row();
    let rest = &mut order[..count - 2];
    for (out, index) in rest
        .iter_mut()
        .zip((0..count).filter(|i| *i != p.first && *i != p.second))
    {
        *out = index;
    }
    let at = if p.pin {
        let pins = rest.iter().take_while(|&&i| row[i].pin).count();
        let shared = p.shared_end.min(rest.len());
        if p.has_cell {
            let dest = target
                .and_then(|slot| rest[..pins].binary_search(&slot).ok())
                .unwrap_or(pins);
            match (p.shows_shared, p.shared) {
                (true, true) => dest.min(shared),
                (true, false) => dest.max(shared),
                _ => dest,
            }
        } else if p.shared {
            shared
        } else {
            pins
        }
    } else {
        kept_end.min(rest.len())
    };
    order.copy_within(at..count - 2, at + 2);
    order[at] = p.first;
    order[at + 1] = p.second;
    true
}

/// # Safety
/// A live exclusive window and count writable output indices.
#[no_mangle]
pub unsafe extern "C" fn phantom_pin_place(
    core: *mut Browser,
    count: usize,
    request: Placement,
    order: *mut usize,
) -> bool {
    unsafe { place(&mut *core, request, write(order, count)) }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Swap {
    copy: usize,
    home: usize,
}

// A home moves immediately before its carried copy. Swift publishes the
// replacement pair first, then closes each copy through normal teardown.
fn copies(swaps: &[Swap], order: &mut [usize]) -> bool {
    if !(1..=2).contains(&swaps.len()) {
        return false;
    }
    for (i, swap) in swaps.iter().enumerate() {
        let slots = [swap.copy, swap.home];
        if swap.copy == swap.home
            || slots.iter().any(|&s| s >= order.len())
            || swaps[..i]
                .iter()
                .any(|prior| slots.contains(&prior.copy) || slots.contains(&prior.home))
        {
            return false;
        }
    }
    let mut at = 0;
    for i in 0..order.len() {
        if swaps.iter().any(|s| s.home == i) {
            continue;
        }
        if let Some(s) = swaps.iter().find(|s| s.copy == i) {
            order[at] = s.home;
            at += 1;
        }
        order[at] = i;
        at += 1;
    }
    true
}

/// # Safety
/// Provide disjoint readable swaps and count writable indices.
#[no_mangle]
pub unsafe extern "C" fn phantom_pin_copies(
    count: usize,
    swaps: *const Swap,
    n: usize,
    order: *mut usize,
) -> bool {
    unsafe { copies(read(swaps, n), write(order, count)) }
}

/// # Safety
/// The pinned ids, pairs and output (one index per pair) must be valid
/// non-overlapping buffers. Local pairs precede parked pairs.
#[no_mangle]
pub unsafe extern "C" fn phantom_pin_members(
    ids: *const Id,
    count: usize,
    pairs: *const Pair,
    n: usize,
    indices: *mut usize,
) -> usize {
    let mut free: HashSet<_> = unsafe { read(ids, count) }.iter().copied().collect();
    let out = unsafe { write(indices, n) };
    let mut used = 0;
    for (i, pair) in unsafe { read(pairs, n) }.iter().enumerate() {
        if free.contains(&pair.first) && free.contains(&pair.second) {
            free.remove(&pair.first);
            free.remove(&pair.second);
            out[used] = i;
            used += 1;
        }
    }
    used
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::{phantom_core_replace, Record};

    #[test]
    fn placement_preserves_the_shared_prefix_and_pair_orientation() {
        let mut core = Browser::default();
        let mut row = [Record::default(); 7];
        for tab in &mut row[..6] {
            tab.pin = true;
        }
        unsafe { phantom_core_replace(&mut core, false, row.as_ptr(), row.len()) };
        let mut p = Placement {
            first: 5,
            second: 4,
            shared_end: 2,
            cell: 0,
            has_cell: true,
            pin: true,
            shared: false,
            shows_shared: true,
        };
        let mut out = [0; 7];
        assert!(place(&mut core, p, &mut out));
        assert_eq!(out, [0, 1, 5, 4, 2, 3, 6]);
        p.shared = true;
        assert!(place(&mut core, p, &mut out));
        assert_eq!(out, [5, 4, 0, 1, 2, 3, 6]);
        p.cell = 99;
        assert!(place(&mut core, p, &mut out));
        assert_eq!(out, [0, 1, 5, 4, 2, 3, 6]);
        p.shared = false;
        assert!(place(&mut core, p, &mut out));
        assert_eq!(out, [0, 1, 2, 3, 5, 4, 6]);
        p.has_cell = false;
        p.pin = false;
        row[3].pin = false;
        row[4].pin = false;
        row[5].pin = false;
        unsafe { phantom_core_replace(&mut core, false, row.as_ptr(), row.len()) };
        assert!(place(&mut core, p, &mut out));
        assert_eq!(out, [0, 1, 2, 5, 4, 3, 6]);
        assert!(!place(&mut core, p, &mut out[..6]));
        p.second = p.first;
        assert!(!place(&mut core, p, &mut out));
    }

    #[test]
    fn carried_homes_move_before_their_own_copies_until_native_close() {
        let mut out = [0; 6];
        let swaps = [Swap { copy: 4, home: 1 }, Swap { copy: 3, home: 5 }];
        assert!(copies(&swaps, &mut out));
        assert_eq!(out, [0, 2, 5, 3, 1, 4]);
        assert!(copies(&swaps[..1], &mut out));
        assert_eq!(out, [0, 2, 3, 1, 4, 5]);
        let before = out;
        assert!(!copies(&[swaps[0], swaps[0]], &mut out));
        assert!(!copies(&[Swap { copy: 6, home: 0 }], &mut out));
        assert_eq!(out, before);
    }

    #[test]
    fn shared_file_prefers_local_pairs_and_does_not_reserve_missing_halves() {
        let ids = [[0; 16], [1; 16], [2; 16], [3; 16]];
        let pairs = [(0, 9), (1, 0), (2, 1), (2, 3), (3, 2)].map(|(a, b)| Pair {
            first: [a; 16],
            second: [b; 16],
        });
        let mut out = [0; 5];
        let n = unsafe {
            phantom_pin_members(
                ids.as_ptr(),
                ids.len(),
                pairs.as_ptr(),
                pairs.len(),
                out.as_mut_ptr(),
            )
        };
        assert_eq!(&out[..n], &[1, 3]);
    }
}
