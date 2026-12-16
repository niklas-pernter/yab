//! Keep a frozen Ctrl+Tab walk separate from the mutable window index.
//! Only the current page needs native tab lookups and picture requests.
use crate::browser::{phantom_core_recent, Browser, Hit};

#[repr(C)]
pub struct Deck {
    hits: *const Hit,
    count: usize,
}

#[derive(Default)]
pub struct Walk {
    hits: Vec<Hit>,
    count: usize,
    lower: usize,
    pending: Vec<u64>,
    next: u64,
}

impl Walk {
    fn deck(&self) -> Deck {
        Deck {
            hits: self.hits.as_ptr(),
            count: self.count,
        }
    }

    fn open(&mut self, core: &Browser, all: bool, capacity: usize) -> Deck {
        // The MRU index already excludes guests, sleeping pins, duplicates
        // and second halves of splits. Reuse its ordering and our storage.
        self.hits.resize(capacity, Hit::default());
        self.count = unsafe { phantom_core_recent(core, all, self.hits.as_mut_ptr(), capacity) };
        self.pending.clear();
        self.deck()
    }

    fn remove(&mut self, index: usize) -> Deck {
        if index < self.count {
            self.hits.copy_within(index + 1..self.count, index);
            self.count -= 1;
            self.pending.clear();
        }
        self.deck()
    }

    fn page(&mut self, lower: usize, upper: usize) -> bool {
        let size = upper.min(self.count).saturating_sub(lower);
        if self.lower == lower && self.pending.len() == size {
            return false;
        }
        self.lower = lower;
        self.pending.clear();
        self.pending.resize(size, 0);
        true
    }

    fn request(&mut self, index: usize) -> u64 {
        let Some(slot) = index
            .checked_sub(self.lower)
            .and_then(|i| self.pending.get_mut(i))
        else {
            return 0;
        };
        if *slot != 0 {
            return 0;
        }
        self.next = self.next.wrapping_add(1).max(1);
        *slot = self.next;
        self.next
    }

    fn settle(&mut self, index: usize, ticket: u64) -> bool {
        let Some(slot) = index
            .checked_sub(self.lower)
            .and_then(|i| self.pending.get_mut(i))
        else {
            return false;
        };
        if ticket == 0 || *slot != ticket {
            return false;
        }
        *slot = 0;
        true
    }
}

#[no_mangle]
pub extern "C" fn phantom_switch_walk_new() -> *mut Walk {
    Box::into_raw(Box::default())
}

/// # Safety
/// Return a walk once, after dropping all borrowed decks.
#[no_mangle]
pub unsafe extern "C" fn phantom_switch_walk_free(walk: *mut Walk) {
    drop(unsafe { Box::from_raw(walk) });
}

/// # Safety
/// Borrow an exclusive walk and an independent live window. Discard the
/// previous deck before this call. Capacity covers both requested rows.
#[no_mangle]
pub unsafe extern "C" fn phantom_switch_walk_open(
    walk: *mut Walk,
    core: *const Browser,
    all: bool,
    capacity: usize,
) -> Deck {
    unsafe { (&mut *walk).open(&*core, all, capacity) }
}

/// # Safety
/// Borrow an exclusive walk after discarding the previous deck.
#[no_mangle]
pub unsafe extern "C" fn phantom_switch_walk_drop(walk: *mut Walk, index: usize) -> Deck {
    unsafe { &mut *walk }.remove(index)
}

/// # Safety
/// Borrow an exclusive walk. The range is half-open.
#[no_mangle]
pub unsafe extern "C" fn phantom_switch_walk_page(
    walk: *mut Walk,
    lower: usize,
    upper: usize,
) -> bool {
    unsafe { &mut *walk }.page(lower, upper)
}

/// # Safety
/// Borrow an exclusive walk. A zero ticket skips duplicate or off-page work.
#[no_mangle]
pub unsafe extern "C" fn phantom_switch_walk_request(walk: *mut Walk, index: usize) -> u64 {
    unsafe { &mut *walk }.request(index)
}

/// # Safety
/// Borrow an exclusive walk. A stale completion never clears a newer ticket.
#[no_mangle]
pub unsafe extern "C" fn phantom_switch_walk_settle(
    walk: *mut Walk,
    index: usize,
    ticket: u64,
) -> bool {
    unsafe { &mut *walk }.settle(index, ticket)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_within_a_page_keeps_work_and_returning_rejects_old_pictures() {
        let mut walk = Walk {
            count: 13,
            ..Walk::default()
        };
        assert!(walk.page(0, 5));
        let first = walk.request(3);
        assert_ne!(first, 0);
        assert!(!walk.page(0, 5));
        assert_eq!(walk.request(3), 0);
        assert!(walk.page(10, 15));
        assert_eq!(walk.request(13), 0);
        assert_eq!(walk.request(9), 0);
        assert_ne!(walk.request(12), 0);
        assert!(walk.page(0, 5));
        let next = walk.request(3);
        assert!(!walk.settle(3, first));
        assert_eq!(walk.request(3), 0);
        assert!(walk.settle(3, next));
        assert!(!walk.settle(3, next));
    }

    #[test]
    fn closing_a_tile_retires_the_old_slot_and_reuses_the_buffer() {
        let mut walk = Walk {
            hits: vec![Hit::default(); 17],
            count: 14,
            ..Walk::default()
        };
        walk.page(10, 14);
        let before = walk.request(12);
        let deck = walk.remove(12);
        assert_eq!(deck.count, 13);
        assert!(walk.page(10, 13));
        assert!(!walk.settle(12, before));
        assert_ne!(walk.request(12), 0);
        assert_eq!(walk.remove(13).count, 13);
        let core = Browser::default();
        let next = walk.open(&core, true, 17);
        assert_eq!(next.hits, deck.hits);
        assert_eq!(next.count, 0);
    }
}
