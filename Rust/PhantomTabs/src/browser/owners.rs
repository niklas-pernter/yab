//! Page identities are process-local integers. Never dereference, serialize
//! or look one up outside its window. A parked offset is global to the pool,
//! while the returned slot belongs to the named space.
use super::{Browser, IdWrapper, Record};
use std::collections::HashMap;

#[repr(C)]
#[derive(Debug, Default, PartialEq)]
pub struct Location {
    space: usize,
    slot: usize,
    found: bool,
    ambiguous: bool,
}

impl Location {
    fn at(r: &Record) -> Self {
        Self {
            space: r.space,
            slot: r.slot,
            found: true,
            ambiguous: false,
        }
    }

    fn ambiguous() -> Self {
        Self {
            ambiguous: true,
            ..Self::default()
        }
    }
}

// During a transfer a page can occur twice. XOR lets removal of either
// occurrence restore the surviving offset without a vector per live page.
// The offset is only ever read when exactly one occurrence remains.
#[derive(Default)]
struct Owners {
    count: usize,
    offsets: usize,
}

#[derive(Default)]
pub(super) struct Pages(HashMap<usize, Owners>);

impl Pages {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    pub(super) fn add(&mut self, page: usize, offset: usize) {
        if page != 0 {
            let entry = self.0.entry(page).or_default();
            entry.count += 1;
            entry.offsets ^= offset;
        }
    }

    // Moving an existing page preserves its owner count, even if the page
    // is shared temporarily during a transfer. Only the XOR needs changing.
    pub(super) fn relocate(&mut self, page: usize, from: usize, to: usize) {
        if page != 0 {
            if let Some(entry) = self.0.get_mut(&page) {
                entry.offsets ^= from ^ to;
            }
        }
    }

    pub(super) fn remove(&mut self, page: usize, offset: usize) {
        if page == 0 {
            return;
        }
        if let Some(entry) = self.0.get_mut(&page) {
            entry.offsets ^= offset;
            entry.count -= 1;
            if entry.count == 0 {
                self.0.remove(&page);
            }
        }
    }
}

/// # Safety
/// The window must be live and exclusively on its owning thread.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_page(
    core: *const Browser,
    parked: bool,
    page: usize,
) -> Location {
    let window = unsafe { &*core };
    if parked && !window.unlisted.is_empty() {
        return Location::ambiguous();
    }
    let pool = if parked { &window.away } else { &window.front };
    match pool.pages.0.get(&page) {
        None => Location::default(),
        Some(owner) if owner.count == 1 => Location::at(&pool.records[owner.offsets]),
        _ => Location::ambiguous(),
    }
}

/// # Safety
/// Borrow a live, immutable window for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_parked(core: *const Browser, id: IdWrapper) -> Location {
    let window = unsafe { &*core };
    let pool = &window.away;
    // Space order in the switcher need not match parked dictionary order.
    if window.unlisted.contains(&id.bytes) {
        return Location::ambiguous();
    }
    match pool.first.get(&id.bytes) {
        None => Location::default(),
        Some(_) if pool.first.len() != pool.records.len() => Location::ambiguous(),
        Some(&i) => Location::at(&pool.records[i]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::phantom_core_patch;

    fn tab(slot: usize, tag: u8, page: usize) -> Record {
        Record {
            slot,
            id: [tag; 16],
            page,
            ..Record::default()
        }
    }

    fn owner(window: &Browser, page: usize) -> Location {
        unsafe { phantom_core_page(window, false, page) }
    }

    #[test]
    fn inserts_removals_and_old_registration_offsets_follow_page_changes() {
        let mut core = Browser::default();
        let row = [tab(0, 1, 9), tab(1, 2, 0), tab(2, 3, 22)];
        core.replace(false, &row);
        assert_eq!(owner(&core, 0), Location::default());
        assert_eq!(owner(&core, 9), Location::at(&row[0]));
        assert!(core.splice(3, 0, 0, &[tab(0, 4, 27)]));
        assert_eq!(owner(&core, 22).slot, 3);
        let mut change = row[2];
        change.page = 30;
        assert!(unsafe { phantom_core_patch(&mut core, false, 2, change) });
        assert_eq!(owner(&core, 22), Location::default());
        assert_eq!(owner(&core, 30).slot, 3);
        assert!(core.splice(4, 1, 2, &[]));
        assert_eq!(owner(&core, 9), Location::default());
        assert_eq!(owner(&core, 30).slot, 1);
        change.page = 0;
        assert!(unsafe { phantom_core_patch(&mut core, false, 2, change) });
        assert_eq!(owner(&core, 30), Location::default());
        assert_eq!(owner(&core, 27), Location::at(&core.front.records[0]));
    }

    #[test]
    fn shifting_duplicate_pages_preserves_both_offsets_until_detachment() {
        let mut core = Browser::default();
        core.replace(false, &[tab(0, 1, 7), tab(1, 2, 8), tab(2, 3, 7)]);
        assert!(core.splice(3, 1, 0, &[tab(1, 4, 9)]));
        assert_eq!(owner(&core, 7), Location::ambiguous());
        assert!(core.patch(false, 0, tab(0, 1, 0)));
        assert_eq!(owner(&core, 7).slot, 3);
        assert_eq!(owner(&core, 8).slot, 2);
        assert_eq!(owner(&core, 9).slot, 1);
    }

    #[test]
    fn overlapping_owners_are_ambiguous_until_one_survives() {
        let mut core = Browser::default();
        core.replace(false, &[tab(0, 1, 7), tab(1, 2, 7), tab(2, 3, 7)]);
        assert_eq!(owner(&core, 7), Location::ambiguous());
        assert!(core.patch(false, 1, tab(1, 2, 8)));
        assert_eq!(owner(&core, 7), Location::ambiguous());
        assert!(core.splice(3, 0, 1, &[]));
        assert_eq!(owner(&core, 7), Location::at(&core.front.records[1]));
        assert_eq!(owner(&core, 8), Location::at(&core.front.records[0]));
        core.replace(false, &[]);
        assert_eq!(owner(&core, 7), Location::default());
        assert_eq!(owner(&core, 8), Location::default());
    }

    #[test]
    fn parked_hits_are_local_and_never_choose_between_conflicting_rows() {
        let mut core = Browser::default();
        let mut row = [tab(0, 1, 10), tab(0, 2, 11)];
        row[0].space = 4;
        row[1].space = 5;
        let parked = |c: &Browser, tag: u8| unsafe {
            phantom_core_parked(c, IdWrapper { bytes: [tag; 16] })
        };
        core.replace(true, &row);
        assert_eq!(owner(&core, 11), Location::default());
        assert_eq!(parked(&core, 2), Location::at(&row[1]));
        assert_eq!(
            unsafe { phantom_core_page(&core, true, 11) },
            Location::at(&row[1])
        );
        assert_eq!(parked(&core, 3), Location::default());
        core.unlisted.insert(row[1].id);
        assert_eq!(parked(&core, 2), Location::ambiguous());
        assert_eq!(
            unsafe { phantom_core_page(&core, true, 11) },
            Location::ambiguous()
        );
        core.unlisted.clear();
        row[0].id = row[1].id;
        core.replace(true, &row);
        assert_eq!(parked(&core, 2), Location::ambiguous());
        assert_eq!(
            unsafe { phantom_core_page(&core, true, 10) },
            Location::at(&row[0])
        );
    }
}
