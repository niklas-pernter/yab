//! Put Away and Recently Closed operate on row slots. Snapshots, URLs,
//! page history, terminal sessions and undo callbacks stay in the host.
use super::{browser::IdWrapper, read, write};
use std::collections::HashMap;

type Id = [u8; 16];

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Archive {
    id: Id,
    picked: bool,
    visible: bool,
    retained: bool,
    terminal: bool,
}

fn partition(row: &[Archive], order: &mut [usize]) -> usize {
    // A replaced object can briefly share an ID. Avoid archiving either
    // copy until the window has settled on a single owner.
    let mut occurrences = HashMap::with_capacity(row.len());
    for tab in row {
        *occurrences.entry(tab.id).or_insert(0usize) += 1;
    }
    let mut left = 0;
    let mut right = row.len();
    for (i, tab) in row.iter().enumerate() {
        if tab.picked && !tab.visible && !tab.retained && !tab.terminal && occurrences[&tab.id] == 1
        {
            right -= 1;
            order[right] = i;
        } else {
            order[left] = i;
            left += 1;
        }
    }
    left
}

/// # Safety
/// Lend count archive candidates and count disjoint writable positions.
#[no_mangle]
pub unsafe extern "C" fn phantom_put_away(
    row: *const Archive,
    count: usize,
    order: *mut usize,
) -> usize {
    unsafe { partition(read(row, count), write(order, count)) }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Ghost {
    batch: Id,
    index: isize,
    batched: bool,
}

// Sequential insertions in ascending old-slot order never touch the
// prefix before the next destination. Keep the uncommitted inserts on a
// stack, including ties at the end of a newly expanded kept section.
fn restore(
    ghosts: &[Ghost],
    batch: Id,
    live: usize,
    kept: usize,
    selected: &mut [usize],
    order: &mut [usize],
) -> usize {
    let mut used = 0;
    for (slot, ghost) in ghosts.iter().enumerate() {
        if ghost.batched && ghost.batch == batch {
            selected[used] = slot;
            used += 1;
        }
    }
    if used == 0 {
        return 0;
    }
    let selected = &mut selected[..used];
    selected.sort_unstable_by_key(|&i| (ghosts[i].index, i));
    let mut pending = Vec::new();
    let mut original = 0;
    let mut written = 0;
    for (offset, &slot) in selected.iter().enumerate() {
        let at = (ghosts[slot].index.max(0) as usize)
            .max(kept)
            .min(live + offset);
        while written < at {
            order[written] = pending.pop().unwrap_or_else(|| {
                let i = original;
                original += 1;
                i
            });
            written += 1;
        }
        pending.push(live + offset);
    }
    for i in pending.into_iter().rev().chain(original..live) {
        order[written] = i;
        written += 1;
    }
    debug_assert_eq!(written, live + used);
    used
}

/// # Safety
/// Lend count ghosts, count exclusive selected slots and live + count
/// exclusive order slots. Read live + returned slots only for nonzero results.
#[no_mangle]
pub unsafe extern "C" fn phantom_reopen(
    ghosts: *const Ghost,
    count: usize,
    batch: IdWrapper,
    live: usize,
    kept: usize,
    selected: *mut usize,
    order: *mut usize,
) -> usize {
    let Some(total) = live.checked_add(count) else {
        return 0;
    };
    unsafe {
        restore(
            read(ghosts, count),
            batch.bytes,
            live,
            kept,
            write(selected, count),
            write(order, total),
        )
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Refile {
    folder: usize,
    position: isize,
    alone: bool,
    kept: bool,
    attach: bool,
}

fn refold(back: &mut [Refile], existing: &[usize], kept: &mut [usize]) -> usize {
    let mut counts = HashMap::new();
    for folder in back
        .iter()
        .map(|tab| tab.folder)
        .chain(existing.iter().copied())
    {
        if folder != 0 {
            *counts.entry(folder).or_insert(0usize) += 1;
        }
    }
    let mut n = 0;
    for (slot, tab) in back.iter_mut().enumerate() {
        tab.attach = tab.folder != 0 && (tab.alone || counts[&tab.folder] >= 2);
        if tab.kept {
            kept[n] = slot;
            n += 1;
        }
    }
    kept[..n].sort_unstable_by_key(|&i| (back[i].position, i));
    n
}

/// # Safety
/// Lend count writable returned tabs, live folder tokens, and count
/// disjoint writable kept slots. Folder token zero means no folder.
#[no_mangle]
pub unsafe extern "C" fn phantom_refold(
    back: *mut Refile,
    count: usize,
    existing: *const usize,
    live: usize,
    kept: *mut usize,
) -> usize {
    unsafe { refold(write(back, count), read(existing, live), write(kept, count)) }
}

/// # Safety
/// Lend count overlap depths. Zero means no shared ancestor. A deeper
/// surviving folder takes precedence over a larger ancestor's span.
#[no_mangle]
pub unsafe extern "C" fn phantom_kept_spot(
    overlap: *const usize,
    count: usize,
    requested: isize,
) -> usize {
    let depths = unsafe { read(overlap, count) };
    let (mut best, mut first, mut end) = (0, 0, count);
    for (i, &depth) in depths.iter().enumerate() {
        if depth > best {
            best = depth;
            first = i;
            end = i + 1;
        } else if depth == best && best != 0 {
            end = i + 1;
        }
    }
    (requested.max(0) as usize).clamp(first, end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_keeps_visible_rows_shells_and_ambiguous_ids() {
        let mut row = [0, 1, 2, 3, 4, 5, 1, 7].map(|id| Archive {
            id: [id; 16],
            picked: true,
            ..Default::default()
        });
        row[0].visible = true;
        row[2].retained = true;
        row[4].terminal = true;
        row[5].picked = false;
        let mut order = [0; 8];
        let remaining = unsafe { phantom_put_away(row.as_ptr(), row.len(), order.as_mut_ptr()) };
        assert_eq!(&order[..remaining], &[0, 1, 2, 4, 5, 6]);
        assert_eq!(&order[remaining..], &[7, 3]);
    }

    #[test]
    fn batch_placement_matches_successive_inserts_after_a_row_change() {
        for live in 0usize..=12 {
            for kept in 0..=live + 1 {
                for stride in 1..=5 {
                    let mut ghosts: Vec<_> = (0..42)
                        .rev()
                        .map(|i| Ghost {
                            batch: [if i % 3 == 0 { 0 } else { 1 }; 16],
                            index: i / stride,
                            batched: i % 5 != 0,
                        })
                        .collect();
                    ghosts[1].index = isize::MIN;
                    ghosts[2].index = isize::MAX;
                    let mut chosen = vec![0; ghosts.len()];
                    let mut order = vec![0; live + ghosts.len()];
                    let n = unsafe {
                        phantom_reopen(
                            ghosts.as_ptr(),
                            ghosts.len(),
                            IdWrapper { bytes: [1; 16] },
                            live,
                            kept,
                            chosen.as_mut_ptr(),
                            order.as_mut_ptr(),
                        )
                    };
                    let mut wanted: Vec<_> = ghosts
                        .iter()
                        .enumerate()
                        .filter_map(|(i, g)| (g.batched && g.batch == [1; 16]).then_some(i))
                        .collect();
                    wanted.sort_by_key(|&i| ghosts[i].index);
                    assert_eq!(&chosen[..n], wanted);
                    let mut expected: Vec<_> = (0..live).collect();
                    for (i, &slot) in wanted.iter().enumerate() {
                        let at = ghosts[slot].index.max(kept as isize) as usize;
                        expected.insert(at.min(expected.len()), live + i);
                    }
                    assert_eq!(&order[..live + n], expected);
                }
            }
        }
    }

    #[test]
    fn no_matching_batch_never_writes_an_order() {
        let mut order = [77; 5];
        assert_eq!(
            restore(&[Ghost::default()], [0; 16], 4, 1, &mut [0], &mut order),
            0
        );
        assert_eq!(order, [77; 5]);
    }

    #[test]
    fn folder_restore_obeys_singleton_rules_and_stable_kept_order() {
        let mut back = [
            (1, 1, false),
            (1, 0, false),
            (2, 0, false),
            (3, 3, true),
            (4, 2, false),
            (0, 5, false),
        ]
        .map(|(folder, position, alone)| Refile {
            folder,
            position,
            alone,
            kept: true,
            attach: false,
        });
        back[3].kept = false;
        let mut kept = [0; 6];
        let n = refold(&mut back, &[4], &mut kept);
        assert_eq!(
            back.map(|tab| tab.attach),
            [true, true, false, true, true, false]
        );
        assert_eq!(&kept[..n], &[1, 2, 0, 4, 5]);
    }

    #[test]
    fn nearest_surviving_ancestor_bounds_the_kept_insertion() {
        let depth = [0, 1, 2, 2, 1, 0];
        let spot = |at| unsafe { phantom_kept_spot(depth.as_ptr(), depth.len(), at) };
        assert_eq!(spot(-20), 2);
        assert_eq!(spot(3), 3);
        assert_eq!(spot(isize::MAX), 4);
        assert_eq!(unsafe { phantom_kept_spot(std::ptr::null(), 0, 15) }, 0);
    }
}
