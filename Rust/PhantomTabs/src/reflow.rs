//! Terminal resize and scrollback layout. Slots are logical ring positions.
//! SwiftTerm applies moves to its own rows so marks, images and styles follow.
use crate::{read, write};

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    count: isize,
    capacity: isize,
    height: isize,
    base: isize,
    display: isize,
    cursor: isize,
    saved: isize,
}

#[repr(C)]
#[derive(Default, Debug, PartialEq)]
pub struct Change {
    push: usize,
    pop: usize,
    trim: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Run {
    at: usize,
    count: usize,
}

impl Viewport {
    // Pull history down only when the cursor occupies the last live row.
    // Otherwise new rows belong below the cursor.
    fn resize(&mut self, old: isize) -> Change {
        let mut change = Change::default();
        let mut pulled = 0;
        let blank = (self.count - self.base - self.cursor - 1).max(0);
        let delta = self.height - old;
        if delta > 0 {
            let grow = delta.min((self.height + self.base - self.count).max(0));
            if blank == 0 {
                pulled = grow.min(self.base);
                self.base -= pulled;
                self.display = (self.display - pulled).max(0);
            }
            self.count += grow - pulled;
            change.push = (grow - pulled) as usize;
        } else {
            let shrink = (-delta).min((self.count - self.height - self.base).max(0));
            let pop = shrink.min(blank);
            self.count -= pop;
            self.base += shrink - pop;
            self.display += shrink - pop;
            change.pop = pop as usize;
        }
        if self.count > self.capacity {
            let trim = self.count - self.capacity;
            self.count = self.capacity;
            self.base = (self.base - trim).max(0);
            self.display = (self.display - trim).max(0);
            self.saved = (self.saved - trim).max(0);
            change.trim = trim as usize;
        }
        self.cursor = self.cursor.min(self.height - 1) + pulled;
        change
    }

    // Widening removes continuation rows. The displayed row can be above
    // the live screen when the user is reading older output.
    fn compact(&mut self, kept: isize) {
        let removed = self.count - kept;
        let screen = (removed - self.base).max(0);
        let pinned = self.display <= self.base;
        self.base = (self.base - removed).max(0);
        if pinned {
            self.display = self.display.min(self.base);
        }
        self.cursor = (self.cursor - screen).max(0);
        self.saved = (self.saved - removed).max(0);
        self.count = kept + screen.min((self.height - kept).max(0));
    }

    // Narrowing works upward, so the next paragraph must see the cursor
    // and bottom boundary left by this one. Pending includes this group.
    fn insert(&mut self, extra: isize, pending: isize) {
        let occupied = if self.base == 0 && self.cursor != self.count - 1 {
            self.cursor
        } else {
            self.count
        };
        let mut shift = extra.min(self.capacity - occupied).max(0);
        if self.base == 0 {
            let pop = shift
                .min((self.height - 1 - self.cursor).max(0))
                .min(self.count);
            self.cursor += pop;
            self.count -= pop;
            shift -= pop;
            if shift > 0 {
                self.base += 1;
                self.display += 1;
                shift -= 1;
            }
        }
        let limit = self.capacity.min(self.count + pending) - self.height;
        let step = shift.min((limit - self.base).max(0));
        if self.display == self.base {
            self.display += step;
        }
        self.base += step;
        self.saved = (self.saved + extra).min(self.base + self.height - 1);
    }
}

/// # Safety
/// Lend exclusive positive terminal dimensions and 32-bit row coordinates.
#[no_mangle]
pub unsafe extern "C" fn phantom_resize_rows(view: *mut Viewport, old_height: isize) -> Change {
    unsafe { &mut *view }.resize(old_height)
}

/// # Safety
/// Lend a valid viewport, ordered disjoint removed ranges and a separate
/// output slot per original row. The result is the number of surviving
/// rows, before any trailing blank rows needed to fill the new viewport.
#[no_mangle]
pub unsafe extern "C" fn phantom_reflow_compact(
    view: *mut Viewport,
    runs: *const Run,
    n: usize,
    slots: *mut usize,
) -> usize {
    let view = unsafe { &mut *view };
    let count = view.count as usize;
    let slots = unsafe { write(slots, count) };
    let mut source = 0;
    let mut kept = 0;
    for run in unsafe { read(runs, n) } {
        let stop = run.at.clamp(source, count);
        for i in source..stop {
            slots[kept] = i;
            kept += 1;
        }
        source = stop.saturating_add(run.count).min(count);
    }
    for i in source..count {
        slots[kept] = i;
        kept += 1;
    }
    view.compact(kept as isize);
    kept
}

/// # Safety
/// Lend an exclusive viewport, a signed 32-bit row delta and the running
/// count of new rows awaiting insertion.
#[no_mangle]
pub unsafe extern "C" fn phantom_reflow_insert(view: *mut Viewport, extra: isize, pending: isize) {
    unsafe { &mut *view }.insert(extra, pending);
}

/// # Safety
/// Borrow insertion groups in descending original row order. Their rows
/// are flattened in group order after the original slots. Supply count
/// disjoint output slots, limited to the ring capacity.
#[no_mangle]
pub unsafe extern "C" fn phantom_reflow_layout(
    runs: *const Run,
    n: usize,
    original: usize,
    slots: *mut usize,
    count: usize,
) -> usize {
    let slots = unsafe { write(slots, count) };
    let mut target = count;
    let mut old = original;
    let mut new = original;
    // Only the tail fits when a resize overflows the history limit.
    for run in unsafe { read(runs, n) } {
        while target > 0 && old > run.at {
            old -= 1;
            target -= 1;
            slots[target] = old;
        }
        let take = target.min(run.count);
        let Some(end) = new.checked_add(run.count) else {
            return 0;
        };
        for i in 0..take {
            target -= 1;
            slots[target] = end - i - 1;
        }
        new = end;
        if target == 0 {
            return count;
        }
    }
    if old < target {
        return 0;
    }
    for (slot, i) in slots[..target].iter_mut().zip(old - target..old) {
        *slot = i;
    }
    count
}

/// # Safety
/// Lend lengths and sorted soft-wrap offsets and one separate flag per
/// wrapped row. A seam exactly at the next boundary belongs to that row.
#[no_mangle]
pub unsafe extern "C" fn phantom_reflow_seams(
    lengths: *const usize,
    rows: usize,
    seams: *const usize,
    nseams: usize,
    soft: *mut bool,
) {
    let lengths = unsafe { read(lengths, rows) };
    let seams = unsafe { read(seams, nseams) };
    let soft = unsafe { write(soft, rows) };
    let mut start = 0usize;
    let mut next = 0;
    for (i, &length) in lengths.iter().enumerate() {
        let end = start.saturating_add(length);
        while next < seams.len() && seams[next] < start {
            next += 1;
        }
        soft[i] = i > 0 && next < seams.len() && seams[next] < end;
        start = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exercise the closed forms against the original one-row-at-a-time rules.
    fn resize_by_row(v: &mut Viewport, old: isize) -> Change {
        let mut result = Change::default();
        let mut above = 0;
        for _ in old..v.height {
            if v.count < v.height + v.base {
                if v.base > 0 && v.count <= v.base + v.cursor + above + 1 {
                    v.base -= 1;
                    above += 1;
                    v.display = (v.display - 1).max(0);
                } else {
                    v.count += 1;
                    result.push += 1;
                }
            }
        }
        for _ in v.height..old {
            if v.count > v.height + v.base {
                if v.count > v.base + v.cursor + 1 {
                    v.count -= 1;
                    result.pop += 1;
                } else {
                    v.base += 1;
                    v.display += 1;
                }
            }
        }
        while v.count > v.capacity {
            v.count -= 1;
            v.base = (v.base - 1).max(0);
            v.display = (v.display - 1).max(0);
            v.saved = (v.saved - 1).max(0);
            result.trim += 1;
        }
        v.cursor = v.cursor.min(v.height - 1) + above;
        result
    }

    #[test]
    fn row_changes_match_the_cursor_and_history_limits() {
        for old in 1..=12 {
            for height in 1..=14 {
                for base in 0..=8 {
                    for display in [0, base / 2, base] {
                        for cursor in 0..old {
                            for history in [base, base + 8] {
                                let mut view = Viewport {
                                    count: old + base,
                                    capacity: height + history,
                                    height,
                                    base,
                                    display,
                                    cursor,
                                    saved: old - 1,
                                };
                                let mut reference = view;
                                assert_eq!(view.resize(old), resize_by_row(&mut reference, old));
                                assert_eq!(view, reference);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn widening_moves_slots_forward_without_losing_the_viewers_place() {
        for display in [2, 4, 6] {
            let mut view = Viewport {
                count: 10,
                capacity: 20,
                height: 4,
                base: 6,
                display,
                cursor: 2,
                saved: 3,
            };
            let runs = [Run { at: 1, count: 2 }, Run { at: 6, count: 1 }];
            let mut order = [usize::MAX; 10];
            let kept = unsafe {
                phantom_reflow_compact(&mut view, runs.as_ptr(), runs.len(), order.as_mut_ptr())
            };
            assert_eq!(&order[..kept], &[0, 3, 4, 5, 7, 8, 9]);
            assert_eq!((view.base, view.display), (3, display.min(3)));
            assert_eq!((view.cursor, view.saved), (2, 0));
            view.compact(1);
            assert_eq!(
                (view.base, view.display, view.count, view.cursor),
                (0, 0, 4, 0)
            );
        }
    }

    #[test]
    fn narrower_rows_adjust_the_cursor_then_scroll_without_moving_a_reader() {
        let mut view = Viewport {
            count: 6,
            capacity: 16,
            height: 6,
            base: 0,
            display: 0,
            cursor: 3,
            saved: 2,
        };
        view.insert(4, 4);
        assert_eq!(
            (view.count, view.base, view.display, view.cursor, view.saved),
            (4, 2, 2, 5, 6)
        );
        view.display = 1;
        view.insert(13, 17);
        assert_eq!((view.base, view.display, view.saved), (10, 1, 15));
        view.insert(2, 19);
        assert_eq!((view.base, view.display, view.saved), (10, 1, 15));
    }

    #[test]
    fn all_clipped_layouts_keep_the_newest_rows() {
        let runs = [
            Run { at: 8, count: 2 },
            Run { at: 6, count: 3 },
            Run { at: 1, count: 4 },
        ];
        for original in 4..=11 {
            let mut expected: Vec<usize> = (0..original).collect();
            let mut start = original;
            for r in runs {
                let at = r.at.min(original);
                expected.splice(at..at, start..start + r.count);
                start += r.count;
            }
            for count in 1..=expected.len() {
                let mut order = vec![0; count];
                let used = unsafe {
                    phantom_reflow_layout(
                        runs.as_ptr(),
                        runs.len(),
                        original,
                        order.as_mut_ptr(),
                        count,
                    )
                };
                assert_eq!(used, count);
                assert_eq!(order, expected[expected.len() - count..]);
            }
        }
    }

    #[test]
    fn soft_seams_are_left_closed_and_right_open() {
        let lengths = [8, 7, 8, 7, 2];
        let seams = [3, 15, 15, 19, 30, 32];
        let mut soft = [false; 5];
        unsafe {
            phantom_reflow_seams(
                lengths.as_ptr(),
                lengths.len(),
                seams.as_ptr(),
                seams.len(),
                soft.as_mut_ptr(),
            );
        }
        assert_eq!(soft, [false, false, true, false, true]);
    }
}
