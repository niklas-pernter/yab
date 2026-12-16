//! What should trigger an immediate session write in the primary window.
//! Ignore focus, titles, visits and navigation within the same eligibility
//! class. Preserve filtered order and exact pin boundaries without hashing.
use super::read;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Member {
    id: [u8; 16],
    pin_end: usize,
    kept: bool,
}

#[derive(Default)]
pub struct Shape {
    saved: Vec<Member>,
    pins: Vec<u8>,
}

impl Shape {
    fn check(&mut self, row: &[Member], pins: &[u8], save: bool) -> bool {
        if self.saved == row && self.pins == pins {
            return false;
        }
        if save {
            self.saved.clear();
            self.saved.extend_from_slice(row);
            self.pins.clear();
            self.pins.extend_from_slice(pins);
        }
        true
    }
}

#[no_mangle]
pub extern "C" fn phantom_shape_new() -> *mut Shape {
    Box::into_raw(Box::<Shape>::default())
}

/// # Safety
/// Release each shape once after the window's last use.
#[no_mangle]
pub unsafe extern "C" fn phantom_shape_free(shape: *mut Shape) {
    if !shape.is_null() {
        drop(unsafe { Box::from_raw(shape) });
    }
}

/// # Safety
/// Exclusively borrow the window and lend the complete eligible row and
/// normalized pin bytes for this call. No input pointers escape.
#[no_mangle]
pub unsafe extern "C" fn phantom_shape_check(
    shape: *mut Shape,
    row: *const Member,
    count: usize,
    pins: *const u8,
    length: usize,
    save: bool,
) -> bool {
    unsafe { (&mut *shape).check(read(row, count), read(pins, length), save) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_pending_only_until_saved_or_reverted() {
        let mut shape = Shape::default();
        let a = Member {
            id: [1; 16],
            pin_end: 0,
            kept: false,
        };
        let b = Member { id: [2; 16], ..a };
        assert!(!shape.check(&[], &[], false));
        assert!(shape.check(&[a, b], &[], true));
        assert!(shape.check(&[b, a], &[], false));
        assert!(!shape.check(&[a, b], &[], false));
        assert!(shape.check(&[a, Member { kept: true, ..b }], &[], false));
        assert!(shape.check(&[a], &[], false));
        assert!(shape.check(&[], &[], true));
        assert!(!shape.check(&[], &[], false));
    }

    #[test]
    fn equal_byte_streams_can_belong_to_different_pins() {
        let mut shape = Shape::default();
        let first = Member {
            id: [1; 16],
            pin_end: 1,
            kept: true,
        };
        let second = Member {
            id: [2; 16],
            pin_end: 3,
            kept: false,
        };
        assert!(shape.check(&[first, second], b"abc", true));
        assert!(shape.check(
            &[
                Member {
                    pin_end: 2,
                    ..first
                },
                second
            ],
            b"abc",
            false
        ));
        assert!(shape.check(&[first, second], b"abd", false));
        assert!(!shape.check(&[first, second], b"abc", false));
    }
}
