//! Input events are reduced against the frozen keyboard order. A tab's
//! changing recency cannot move it beneath an in-progress gesture.
type Id = [u8; 16];

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Cursor {
    count: usize,
    at: usize,
    lower: usize,
    upper: usize,
}

impl Cursor {
    fn new(count: usize, at: usize, page: usize) -> Self {
        let at = at.min(count.saturating_sub(1));
        let page = page.max(1);
        let lower = at / page * page;
        Self {
            count,
            at,
            lower,
            upper: count.min(lower.saturating_add(page)),
        }
    }
}

#[no_mangle]
pub extern "C" fn phantom_begin(count: usize, leads: bool, by: isize, page: usize) -> Cursor {
    let at = if by > 0 {
        usize::from(leads)
    } else {
        count.saturating_sub(1)
    };
    Cursor::new(count, at, page)
}

#[no_mangle]
pub extern "C" fn phantom_advance(
    cursor: Cursor,
    by: isize,
    columns: usize,
    page: usize,
) -> Cursor {
    let n = cursor.count;
    if n < 2 {
        return Cursor::new(n, 0, page);
    }
    let at = cursor.at.min(n - 1);
    // Up and down stop at the edge of a partial row, then wrap. Horizontal
    // commands use their entire signed distance, including a negative wrap.
    let delta = if columns == 0 {
        by.unsigned_abs()
    } else if by < 0 {
        columns.min(at.max(1))
    } else {
        columns.min((n - 1 - at).max(1))
    } % n;
    let next = if by < 0 {
        if delta > at {
            n - (delta - at)
        } else {
            at - delta
        }
    } else if delta >= n - at {
        delta - (n - at)
    } else {
        at + delta
    };
    Cursor::new(n, next, page)
}

#[no_mangle]
pub extern "C" fn phantom_pick(cursor: Cursor, index: usize, remove: bool, page: usize) -> Cursor {
    if index >= cursor.count {
        return cursor;
    }
    if !remove {
        return Cursor::new(cursor.count, index, page);
    }
    let at = if cursor.at > index {
        cursor.at - 1
    } else {
        cursor.at
    };
    Cursor::new(cursor.count - 1, at, page)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Hold {
    id: Id,
    attempt: isize,
    pending: bool,
}

/// # Safety
/// Lend a writable hold and a disjoint target ID, or null to cancel.
#[no_mangle]
pub unsafe extern "C" fn phantom_hold(hold: *mut Hold, target: *const Id) -> isize {
    let hold = unsafe { &mut *hold };
    if let Some(id) = unsafe { target.as_ref() } {
        hold.id = *id;
        hold.attempt = hold.attempt.wrapping_add(1);
        hold.pending = true;
    } else {
        hold.pending = false;
    }
    hold.attempt
}

/// # Safety
/// Borrow a live hold and target for the duration of the check.
#[no_mangle]
pub unsafe extern "C" fn phantom_holds(
    hold: *const Hold,
    target: *const Id,
    attempt: isize,
) -> bool {
    let hold = unsafe { &*hold };
    hold.pending && hold.attempt == attempt && hold.id == unsafe { *target }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_walk_matches_all_directions_and_partial_rows() {
        assert_eq!(phantom_begin(0, true, 1, 5), Cursor::default());
        for n in 1..40 {
            assert_eq!(phantom_begin(n, false, 1, 5).at, 0);
            assert_eq!(phantom_begin(n, true, 1, 5).at, 1.min(n - 1));
            assert_eq!(phantom_begin(n, true, -1, 5).at, n - 1);
            for at in 0..n {
                let cursor = phantom_pick(phantom_begin(n, false, 1, 5), at, false, 5);
                assert_eq!(cursor.lower, at / 5 * 5);
                assert_eq!(cursor.upper, n.min(at / 5 * 5 + 5));
                for width in 0..=8 {
                    for by in [-13, -1, 1, 13] {
                        let step = if width == 0 {
                            by
                        } else if by < 0 {
                            -(width.min(at.max(1)) as isize)
                        } else {
                            width.min((n - at - 1).max(1)) as isize
                        };
                        let expected = (at as isize + step).rem_euclid(n as isize);
                        assert_eq!(phantom_advance(cursor, by, width, 5).at, expected as usize);
                    }
                }
                for i in 0..n {
                    let removed = phantom_pick(cursor, i, true, 5);
                    assert_eq!(removed.count, n - 1);
                    assert_eq!(
                        removed.at,
                        if at > i || at == n - 1 {
                            at.saturating_sub(1)
                        } else {
                            at
                        }
                    );
                }
            }
        }
    }

    #[test]
    fn same_page_on_second_attempt_rejects_first_callback() {
        let mut hold = Hold::default();
        let a = [1; 16];
        let b = [2; 16];
        unsafe {
            let old = phantom_hold(&mut hold, &a);
            assert!(phantom_holds(&hold, &a, old));
            phantom_hold(&mut hold, std::ptr::null());
            assert!(!phantom_holds(&hold, &a, old));
            let now = phantom_hold(&mut hold, &a);
            assert!(!phantom_holds(&hold, &a, old));
            assert!(!phantom_holds(&hold, &b, now));
            assert!(phantom_holds(&hold, &a, now));
        }
    }
}
