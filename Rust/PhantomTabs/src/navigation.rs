//! Keyboard visibility, dragging and Recently Closed use a single row
//! snapshot. IDs and positions suffice, even for a sleeping terminal.
use super::{read, write};
use std::collections::HashSet;

type Id = [u8; 16];

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct NavigationTab {
    end: usize,
    sealed: bool,
    bare: bool,
    shown: bool,
    open: bool,
}

// Folder chains are concatenated in row order. An open child of a shut
// parent can still have a visible preview but is not a keyboard target.
fn navigation(
    row: &[NavigationTab],
    paths: &[bool],
    mut skip: Option<&mut [bool]>,
    mut slots: Option<&mut [usize]>,
) -> usize {
    let mut start = 0;
    let mut used = 0;
    for (i, tab) in row.iter().enumerate() {
        let hidden = tab.sealed
            || if tab.bare {
                !tab.shown
            } else {
                !tab.open
                    || !paths
                        .get(start..tab.end)
                        .is_some_and(|path| path.iter().all(|&open| open))
            };
        start = tab.end;
        if let Some(skip) = &mut skip {
            skip[i] = hidden;
        }
        if !hidden {
            if let Some(slots) = &mut slots {
                slots[used] = i;
            }
            used += 1;
        }
    }
    used
}

/// # Safety
/// Lend count rows and npaths path flags. Each non-null output must be
/// exclusive and have room for count elements.
#[no_mangle]
pub unsafe extern "C" fn phantom_navigation(
    row: *const NavigationTab,
    count: usize,
    paths: *const bool,
    npaths: usize,
    skip: *mut bool,
    slots: *mut usize,
) -> usize {
    unsafe {
        navigation(
            read(row, count),
            read(paths, npaths),
            (!skip.is_null()).then(|| write(skip, count)),
            (!slots.is_null()).then(|| write(slots, count)),
        )
    }
}

/// # Safety
/// Lend nslots visible positions. The last raw index means the last visible
/// tab, even when many tabs after it are hidden. Count denotes no match.
#[no_mangle]
pub unsafe extern "C" fn phantom_numbered(
    index: isize,
    slots: *const usize,
    nslots: usize,
    count: usize,
) -> usize {
    let Some(index) = usize::try_from(index).ok().filter(|&i| i < count) else {
        return count;
    };
    let open = unsafe { read(slots, nslots) };
    if index + 1 == count {
        open.last()
    } else {
        open.get(index)
    }
    .copied()
    .unwrap_or(count)
    .min(count)
}

// The actual permutation is shared with phantom_move. Resolve the drag or
// keyboard destination before disturbing the folder and undo bookkeeping.
#[no_mangle]
pub extern "C" fn phantom_drag_target(
    count: usize,
    pinned: usize,
    from: usize,
    mate: usize,
    pin: bool,
    nudge: bool,
    requested: isize,
) -> usize {
    if from >= count || pinned > count || mate > count {
        return count;
    }
    let other = if mate == count { from } else { mate };
    let target = if !nudge {
        usize::try_from(requested).unwrap_or(count)
    } else if requested > 0 {
        from.max(other) + 1
    } else {
        from.min(other).checked_sub(1).unwrap_or(count)
    };
    if target >= count || target == from || (target < pinned) != pin {
        count
    } else {
        target
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ClosedTab {
    id: Id,
    batch: Id,
    batched: bool,
    added: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TidyBatch {
    id: Id,
    empty: bool,
    keep: bool,
}

fn trim(list: &mut [ClosedTab], previous: &[Id], tidy: &mut [TidyBatch]) -> usize {
    let excess = list.len().saturating_sub(12);
    let start = match list.last().filter(|last| last.batched) {
        Some(last) => list[..excess]
            .iter()
            .position(|item| item.batched && item.batch == last.batch)
            .unwrap_or(excess),
        None => excess,
    };
    let old: HashSet<_> = previous.iter().copied().collect();
    let mut retained = HashSet::new();
    for tab in &mut list[start..] {
        tab.added = !old.contains(&tab.id);
        if !tidy.is_empty() && tab.batched {
            retained.insert(tab.batch);
        }
    }
    for batch in tidy {
        batch.keep = batch.empty || retained.contains(&batch.id);
    }
    start
}

/// # Safety
/// Lend count exclusive snapshots, nprevious read-only IDs and ntidy
/// exclusive batches. Returns the first surviving snapshot.
#[no_mangle]
pub unsafe extern "C" fn phantom_trim_ghosts(
    list: *mut ClosedTab,
    count: usize,
    previous: *const Id,
    nprevious: usize,
    tidy: *mut TidyBatch,
    ntidy: usize,
) -> usize {
    unsafe {
        trim(
            write(list, count),
            read(previous, nprevious),
            write(tidy, ntidy),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_and_number_keys_agree_on_reachable_places() {
        let visible = NavigationTab {
            open: true,
            ..Default::default()
        };
        let row = [
            visible,
            NavigationTab {
                sealed: true,
                ..visible
            },
            NavigationTab {
                end: 2,
                shown: true,
                ..visible
            },
            NavigationTab { end: 4, ..visible },
            NavigationTab {
                end: 4,
                bare: true,
                shown: true,
                ..Default::default()
            },
            NavigationTab {
                end: 4,
                bare: true,
                ..visible
            },
            NavigationTab {
                end: 4,
                shown: true,
                ..Default::default()
            },
        ];
        let mut skip = [false; 7];
        let mut slots = [0; 7];
        let n = navigation(
            &row,
            &[false, true, true, true],
            Some(&mut skip),
            Some(&mut slots),
        );
        assert_eq!(skip, [false, true, true, false, false, true, true]);
        assert_eq!(&slots[..n], &[0, 3, 4]);
        unsafe {
            assert_eq!(crate::phantom_step(skip.as_ptr(), 7, 0, -1), 4);
            assert_eq!(crate::phantom_step(skip.as_ptr(), 7, 0, 1), 3);
            assert_eq!(phantom_numbered(1, slots.as_ptr(), n, 7), 3);
            assert_eq!(phantom_numbered(3, slots.as_ptr(), n, 7), 7);
            assert_eq!(phantom_numbered(6, slots.as_ptr(), n, 7), 4);
            assert_eq!(phantom_numbered(-1, slots.as_ptr(), n, 7), 7);
            assert_eq!(phantom_numbered(6, slots.as_ptr(), 0, 7), 7);
        }
    }

    #[test]
    fn drag_respects_the_pin_boundary_and_keyboard_moves_the_whole_split() {
        assert_eq!(phantom_drag_target(6, 2, 3, 4, false, true, 1), 5);
        assert_eq!(phantom_drag_target(6, 2, 4, 3, false, true, -1), 2);
        assert_eq!(phantom_drag_target(6, 2, 3, 2, false, true, -1), 6);
        assert_eq!(phantom_drag_target(6, 2, 4, 5, false, true, 1), 6);
        assert_eq!(phantom_drag_target(6, 2, 0, 6, true, true, -1), 6);
        assert_eq!(phantom_drag_target(6, 2, 1, 6, true, false, 2), 6);
        assert_eq!(phantom_drag_target(6, 2, 3, 6, false, false, 1), 6);
        assert_eq!(phantom_drag_target(6, 2, 0, 6, true, false, 1), 1);
        assert_eq!(phantom_drag_target(6, 2, 2, 6, false, false, 2), 6);
        assert_eq!(phantom_drag_target(6, 2, 2, 6, false, false, -1), 6);
    }

    #[test]
    fn trim_preserves_whole_latest_batch_and_empty_folder_undo_only() {
        let mut ghosts: Vec<_> = (0..40)
            .map(|i| ClosedTab {
                id: [i; 16],
                batch: [u8::from(i >= 20); 16],
                batched: true,
                added: false,
            })
            .collect();
        let mut tidy = [
            TidyBatch {
                id: [0; 16],
                ..Default::default()
            },
            TidyBatch {
                id: [1; 16],
                ..Default::default()
            },
            TidyBatch {
                id: [2; 16],
                empty: true,
                ..Default::default()
            },
        ];
        assert_eq!(trim(&mut ghosts, &[[20; 16]], &mut tidy), 20);
        assert!(!ghosts[20].added);
        assert!(ghosts[21..].iter().all(|tab| tab.added));
        assert_eq!(tidy.map(|b| b.keep), [false, true, true]);
        ghosts.push(ClosedTab::default());
        assert_eq!(trim(&mut ghosts, &[], &mut tidy), 29);
        assert_eq!(trim(&mut [], &[], &mut tidy), 0);
        assert_eq!(tidy.map(|b| b.keep), [false, false, true]);
    }

    #[test]
    fn trim_matches_the_original_prefix_walk_for_interleaved_batches() {
        for n in 0..60 {
            let mut list: Vec<_> = (0..n)
                .map(|i| ClosedTab {
                    batch: [i % 5; 16],
                    batched: i % 4 != 0,
                    ..Default::default()
                })
                .collect();
            let mut expected = &list[..];
            while expected.len() > 12
                && (!expected[0].batched
                    || !expected.last().unwrap().batched
                    || expected[0].batch != expected.last().unwrap().batch)
            {
                expected = &expected[1..];
            }
            let drop = list.len() - expected.len();
            assert_eq!(trim(&mut list, &[], &mut []), drop);
        }
    }
}
