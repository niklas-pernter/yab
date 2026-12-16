//! VT screen movement. Only Swift touches line objects and their attached
//! selections, images and semantic marks. The ring holds one owning slot per
//! line, including when a scroll region straddles the physical end.
use super::cells::{seam, Cells};
use super::motion::Screen;
use super::{read, write};
use std::{ffi::c_void, ptr};

#[repr(C)]
pub struct Advance {
    y: isize,
    carriage: isize,
    return_x: isize,
    scroll: bool,
}

// LF and IND have the same vertical bounds. A horizontal margin prevents
// scrolling at the edge, but doesn't prevent motion on other rows.
#[no_mangle]
pub extern "C" fn phantom_advance_line(screen: Screen, reverse: bool, returning: bool) -> Advance {
    let s = screen.bounds();
    // A CR before LF can move a cursor outside the right margin back
    // inside, allowing the LF to scroll. It ignores origin mode.
    let return_x = if s.margins && s.x >= s.left {
        s.left
    } else {
        0
    };
    let x = if returning { return_x } else { s.x };
    let edge = s.y == if reverse { s.top } else { s.bottom };
    let scroll = edge && (!s.margins || (s.left..=s.right).contains(&x));
    let y = if edge {
        s.y
    } else if reverse {
        s.y.saturating_sub(1).max(0)
    } else {
        s.y.saturating_add(1).min(s.rows - 1)
    };
    Advance {
        y,
        return_x,
        carriage: if s.origin && s.margins { s.left } else { 0 },
        scroll,
    }
}

#[derive(Default, Debug, Clone, Copy)]
#[repr(C)]
pub struct LineShift {
    top: isize,
    bottom: isize,
    left: isize,
    right: isize,
    delta: isize,
    columns: bool,
    history: bool,
    clear_pending: bool,
}

// Commands use their CSI final byte. Preserve the requested distance for
// selection and image updates even if all cells in the region become blank.
#[no_mangle]
pub extern "C" fn phantom_line_shift(
    screen: Screen,
    command: u8,
    amount: isize,
    history: bool,
) -> LineShift {
    let s = screen.bounds();
    let edit = matches!(command, b'L' | b'M');
    let mut result = LineShift {
        top: if edit { s.y } else { s.top },
        bottom: s.bottom,
        left: if s.margins { s.left } else { 0 },
        right: if s.margins { s.right } else { s.cols - 1 },
        columns: s.margins,
        ..Default::default()
    };
    if edit {
        if !(s.top..=s.bottom).contains(&s.y) {
            return result;
        }
        result.clear_pending = command == b'L';
        if s.margins && !(s.left..=s.right).contains(&s.x) {
            return result;
        }
    }
    let n = amount.max(1);
    result.delta = match command {
        b'L' => n.min(s.bottom - s.y + 1),
        b'M' => -n.min(s.rows.saturating_add(1)),
        b'T' => n.min(s.rows),
        b'S' => {
            let full = result.left == 0 && result.right == s.cols - 1;
            result.history = full && history && s.top == 0;
            if result.history {
                -n.min(s.bottom + 1)
            } else {
                -n.min(s.rows.saturating_mul(2))
            }
        }
        _ => 0,
    };
    result
}

fn rotate<T>(
    slots: &mut [T],
    head: usize,
    count: usize,
    top: usize,
    bottom: usize,
    delta: isize,
) -> bool {
    let capacity = slots.len();
    if head >= capacity || count > capacity || top > bottom || bottom >= count {
        return false;
    }
    let len = bottom - top + 1;
    let amount = delta.unsigned_abs().min(len);
    // The caller replaces the entire region in this case.
    if amount == 0 || amount == len {
        return true;
    }
    let right = if delta > 0 { amount } else { len - amount };
    let start = (head + top) % capacity;
    if start + len <= capacity {
        slots[start..start + len].rotate_right(right);
    } else {
        // A wrapped slice has two segments. Avoid touching any other slot,
        // allocating scratch storage, or copying the whole scrollback.
        let mut reverse = |from: usize, to: usize| {
            for i in 0..(to - from) / 2 {
                slots.swap(
                    (start + from + i) % capacity,
                    (start + to - 1 - i) % capacity,
                );
            }
        };
        reverse(0, len);
        reverse(0, right);
        reverse(right, len);
    }
    true
}

/// # Safety
/// Lend capacity initialized, pointer-sized optional references exclusively.
/// Values are only permuted. Rust never dereferences or retains a line.
#[no_mangle]
pub unsafe extern "C" fn phantom_rotate_lines(
    slots: *mut *mut c_void,
    capacity: usize,
    head: usize,
    count: usize,
    top: usize,
    bottom: usize,
    delta: isize,
) -> bool {
    rotate(
        unsafe { write(slots, capacity) },
        head,
        count,
        top,
        bottom,
        delta,
    )
}

/// # Safety
/// Lend the descriptors and their live row buffers for the duration of the
/// call. Each page must be exclusive and use the same cell identifiers.
/// Check the entire region before the first write, so a rejected operation
/// can safely fall back to the host's per-row semantic movement.
#[no_mangle]
pub unsafe extern "C" fn phantom_shift_columns(
    pages: *const Cells,
    count: usize,
    left: usize,
    width: usize,
    delta: isize,
    fill: u64,
) -> bool {
    let rows = unsafe { read(pages, count) };
    if width == 0 || rows.iter().any(|row| !row.contains(left, width)) {
        return false;
    }
    let n = delta.unsigned_abs().min(count);
    if n == 0 {
        return true;
    }
    // Work away from the source so each column fragment is copied once.
    for i in 0..count {
        let destination = if delta < 0 { i } else { count - 1 - i };
        let dst = unsafe { rows[destination].base.add(left) };
        if i < count - n {
            let source = if delta < 0 {
                destination + n
            } else {
                destination - n
            };
            unsafe { ptr::copy(rows[source].base.add(left), dst, width) };
        } else {
            unsafe { write(dst, width) }.fill(fill);
        }
    }
    true
}

#[repr(C)]
#[derive(Default)]
pub struct Erased {
    start: usize,
    end: usize,
    changes: usize,
}

/// # Safety
/// Lend a writable page. Erase only runs of unprotected cells. Track the
/// outer written range, seam repairs and row generation for SwiftTerm.
#[no_mangle]
pub unsafe extern "C" fn phantom_erase_protected(
    page: Cells,
    start: usize,
    end: usize,
    fill: u64,
) -> Erased {
    const PROTECTED: u64 = 1 << 44;
    let row = unsafe { write(page.base, page.count) };
    let end = end.min(row.len());
    let mut i = start;
    let mut result = Erased::default();
    while i < end {
        if row[i] & PROTECTED != 0 {
            i += 1;
            continue;
        }
        let first = i;
        while i < end && row[i] & PROTECTED == 0 {
            i += 1;
        }
        if result.changes == 0 {
            result.start = first;
        }
        result.end = i;
        result.changes += 1 + seam(row, first) as usize + seam(row, i) as usize;
        row[first..i].fill(fill);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> Screen {
        Screen {
            x: 5,
            y: 4,
            cols: 12,
            rows: 8,
            left: 2,
            right: 9,
            top: 1,
            bottom: 5,
            margins: true,
            origin: false,
        }
    }

    #[test]
    fn edge_motion_preserves_margins_and_distinct_line_modes() {
        let mut s = screen();
        let next = phantom_advance_line(s, false, false);
        assert_eq!((next.y, next.scroll, next.carriage), (5, false, 0));
        s.y = 5;
        s.origin = true;
        let next = phantom_advance_line(s, false, false);
        assert_eq!((next.y, next.scroll, next.carriage), (5, true, 2));
        s.x = 10;
        assert!(!phantom_advance_line(s, false, false).scroll);
        let newline = phantom_advance_line(s, false, true);
        assert!(newline.scroll);
        assert_eq!(newline.return_x, 2);
        s.x = 1;
        let outside = phantom_advance_line(s, false, true);
        assert_eq!(
            (outside.scroll, outside.return_x, outside.carriage),
            (false, 0, 2)
        );
        s.y = 6;
        assert_eq!(phantom_advance_line(s, false, false).y, 7);
        s.y = 1;
        assert!(!phantom_advance_line(s, true, false).scroll);
        s.x = 2;
        assert!(phantom_advance_line(s, true, false).scroll);
        s.y = 0;
        assert_eq!(phantom_advance_line(s, true, false).y, 0);
    }

    #[test]
    fn command_ranges_and_history_require_a_full_width_top_region() {
        let mut s = screen();
        let insert = phantom_line_shift(s, b'L', 65535, true);
        assert_eq!((insert.top, insert.bottom, insert.delta), (4, 5, 2));
        assert!(insert.clear_pending && insert.columns);
        assert_eq!(phantom_line_shift(s, b'M', 0, true).delta, -1);
        assert_eq!(phantom_line_shift(s, b'T', 65535, true).delta, 8);
        s.x = 0;
        assert_eq!(phantom_line_shift(s, b'L', 9, true).delta, 0);
        assert_eq!(phantom_line_shift(s, b'M', 9, true).delta, 0);
        s.top = 0;
        assert!(!phantom_line_shift(s, b'S', 1, true).history);
        s.margins = false;
        let up = phantom_line_shift(s, b'S', 65535, true);
        assert!(up.history);
        assert_eq!(up.delta, -6);
        assert_eq!(phantom_line_shift(s, b'S', 65535, false).delta, -16);
    }

    #[test]
    fn wrapped_permutations_preserve_slots_outside_the_region() {
        for capacity in 1..=10 {
            for head in 0..capacity {
                for first in 0..capacity {
                    for last in first..capacity {
                        for by in -12isize..=12 {
                            let mut actual: Vec<_> = (0..capacity).collect();
                            let mut expected = actual.clone();
                            expected.rotate_left(head);
                            let n = by.unsigned_abs().min(last - first + 1);
                            if by > 0 {
                                expected[first..=last].rotate_right(n);
                            } else {
                                expected[first..=last].rotate_left(n);
                            }
                            expected.rotate_right(head);
                            assert!(rotate(&mut actual, head, last + 1, first, last, by));
                            assert_eq!(actual, expected);
                        }
                    }
                }
            }
        }
        let mut row = [0, 1, 2];
        assert!(!rotate(&mut row, 0, 2, 1, 2, 1));
        assert!(!rotate(&mut row, 3, 3, 0, 2, 1));
        assert_eq!(row, [0, 1, 2]);
    }

    #[test]
    fn column_moves_are_bounded_and_validate_all_rows_before_writing() {
        let mut rows = [
            [1, 2, 3, 4],
            [5, 6, 7, 8],
            [9, 10, 11, 12],
            [13, 14, 15, 16],
        ];
        let mut pages: Vec<_> = rows
            .iter_mut()
            .map(|r| Cells {
                base: r.as_mut_ptr(),
                count: r.len(),
            })
            .collect();
        unsafe {
            assert!(phantom_shift_columns(pages.as_ptr(), 4, 1, 2, -2, 0));
            assert_eq!(
                rows,
                [
                    [1, 10, 11, 4],
                    [5, 14, 15, 8],
                    [9, 0, 0, 12],
                    [13, 0, 0, 16]
                ]
            );
            assert!(phantom_shift_columns(pages.as_ptr(), 4, 1, 2, 1, 20));
            pages[3].count = 2;
            assert!(!phantom_shift_columns(pages.as_ptr(), 4, 1, 2, -2, 30));
            assert_eq!(
                rows,
                [
                    [1, 20, 20, 4],
                    [5, 10, 11, 8],
                    [9, 14, 15, 12],
                    [13, 0, 0, 16]
                ]
            );
        }
    }

    #[test]
    fn erase_repairs_cut_pairs_and_skips_protected_islands() {
        use crate::grid::{TAIL, WIDE};
        let marked = 1 << 44;
        let mut row = [WIDE | 8, TAIL, marked | 12, 20, 24, marked | 4];
        let page = Cells {
            base: row.as_mut_ptr(),
            count: row.len(),
        };
        let edit = unsafe { phantom_erase_protected(page, 1, 100, 16) };
        assert_eq!((edit.start, edit.end, edit.changes), (1, 5, 3));
        assert_eq!(row, [0, 16, marked | 12, 16, 16, marked | 4]);
        assert_eq!(unsafe { phantom_erase_protected(page, 2, 3, 0) }.changes, 0);
    }
}
