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

// One keyboard command. The host answers only the requested contiguous
// ranges, in row order. The first range is as small as the requested rank.
const WINDOW: usize = 32;

#[repr(C)]
#[derive(Default)]
pub struct KeyWalk {
    total: usize,
    start: usize,
    length: usize,
    remaining: usize,
    target: usize,
    filled: usize,
    reverse: bool,
}

impl KeyWalk {
    fn request(&mut self, from: usize, width: usize) {
        let room = if self.reverse {
            from + 1
        } else {
            self.total - from
        };
        self.length = room.min(self.remaining).min(width).min(WINDOW);
        self.start = if self.reverse {
            from + 1 - self.length
        } else {
            from
        };
    }

    fn consume(&mut self, rows: &[NavigationTab], paths: &[bool], out: &mut [usize]) {
        if self.length == 0
            || self.length > WINDOW
            || rows.len() != self.length
            || self.remaining < self.length
            || self.target > out.len()
            || self.filled >= self.target
            || self.start >= self.total
            || self.length > self.total - self.start
        {
            self.length = 0;
            return;
        }
        let mut slots = [0; WINDOW];
        let n = navigation(rows, paths, None, Some(&mut slots));
        for i in 0..n {
            let offset = slots[if self.reverse { n - i - 1 } else { i }];
            out[self.filled] = self.start + offset;
            self.filled += 1;
            if self.filled == self.target {
                self.length = 0;
                return;
            }
        }
        self.remaining -= self.length;
        let next = if self.reverse {
            self.start.checked_sub(1).unwrap_or(self.total - 1)
        } else if self.start + self.length == self.total {
            0
        } else {
            self.start + self.length
        };
        // A folded group may hide many consecutive tabs. Grow the batch
        // after a miss, without crossing either end or revisiting the origin.
        self.request(next, (self.length * 2).max(4));
    }
}

// A nonzero direction steps from the active tab, with one wrap. Otherwise
// request the first limit visible tabs, or the last visible tab for zero.
#[no_mangle]
pub extern "C" fn phantom_key_walk(
    count: usize,
    from: usize,
    direction: isize,
    limit: usize,
) -> KeyWalk {
    if count == 0 || (direction != 0 && (from >= count || count == 1)) {
        return KeyWalk::default();
    }
    let (first, target) = if direction < 0 {
        (from.checked_sub(1).unwrap_or(count - 1), 1)
    } else if direction > 0 {
        (if from + 1 == count { 0 } else { from + 1 }, 1)
    } else if limit == 0 {
        (count - 1, 1)
    } else {
        (0, limit.min(count))
    };
    let mut walk = KeyWalk {
        total: count,
        remaining: count - usize::from(direction != 0),
        target,
        reverse: direction < 0 || (direction == 0 && limit == 0),
        ..KeyWalk::default()
    };
    walk.request(first, target);
    walk
}

/// # Safety
/// Exclusively borrow a walk and its capacity-element output across this
/// call. Supply the current requested rows and their local ancestor flags.
#[no_mangle]
pub unsafe extern "C" fn phantom_key_feed(
    walk: &mut KeyWalk,
    rows: *const NavigationTab,
    count: usize,
    paths: *const bool,
    npaths: usize,
    out: *mut usize,
    capacity: usize,
) {
    unsafe { walk.consume(read(rows, count), read(paths, npaths), write(out, capacity)) }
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

    fn walk(
        row: &[NavigationTab],
        from: usize,
        direction: isize,
        limit: usize,
    ) -> (Vec<usize>, usize) {
        let mut cursor = phantom_key_walk(row.len(), from, direction, limit);
        let mut out = vec![usize::MAX; cursor.target];
        let mut examined = 0;
        while cursor.length > 0 {
            let batch = &row[cursor.start..cursor.start + cursor.length];
            examined += batch.len();
            assert!(examined <= row.len());
            cursor.consume(batch, &[], &mut out);
        }
        out.truncate(cursor.filled);
        (out, examined)
    }

    #[test]
    fn adjacent_steps_and_digits_borrow_only_the_required_slots() {
        let row = [NavigationTab {
            open: true,
            ..Default::default()
        }; 512];
        assert_eq!(walk(&row, 250, 1, 0), (vec![251], 1));
        assert_eq!(walk(&row, 0, -1, 0), (vec![511], 1));
        assert_eq!(walk(&row, 511, 1, 0), (vec![0], 1));
        assert_eq!(walk(&row, 0, 0, 0), (vec![511], 1));
        assert_eq!(walk(&row, 0, 0, 4), (vec![0, 1, 2, 3], 4));
    }

    #[test]
    fn keyboard_ranges_follow_the_same_order_as_a_full_scan() {
        let mut row = vec![NavigationTab::default(); 205];
        for i in [1, 78, 79, 181, 185, 198] {
            row[i].open = true;
        }
        row[79].sealed = true;
        for from in 0..row.len() {
            for direction in [-1, 1] {
                let hits = walk(&row, from, direction, 0).0;
                let expected = (1..row.len())
                    .map(|delta| {
                        if direction > 0 {
                            (from + delta) % row.len()
                        } else {
                            (from + row.len() - delta) % row.len()
                        }
                    })
                    .find(|&i| row[i].open && !row[i].sealed);
                assert_eq!(hits.first().copied(), expected);
            }
        }
        assert_eq!(walk(&row, 0, 0, 0).0, [198]);
        assert_eq!(walk(&row, 0, 0, 8).0, [1, 78, 181, 185, 198]);
        row.fill(NavigationTab::default());
        row[87].open = true;
        assert_eq!(walk(&row, 87, 1, 0), (vec![], row.len() - 1));
        assert_eq!(walk(&row, 87, -1, 0), (vec![], row.len() - 1));
    }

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
