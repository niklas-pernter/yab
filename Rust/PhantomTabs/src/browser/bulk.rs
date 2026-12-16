//! Multi-selection and bulk close commands share the front row index. Neither
//! planning nor reconciling a selection visits parked tabs or wakes a page.
use super::{Browser, Id, Pool};
use crate::{read, write};
use std::collections::HashSet;

#[repr(C)]
#[derive(Default, Debug, PartialEq)]
pub struct Selection {
    first: usize,
    count: usize,
}

impl Pool {
    fn picks(&self, ids: &[Id], focus: Option<Id>, ordered: bool, out: &mut [usize]) -> usize {
        let dense = !out.is_empty() && ids.len() > self.records.len() / 4;
        let mut count = 0;
        let mut emit = |slot| {
            if let Some(dst) = out.get_mut(count) {
                *dst = slot;
            }
            count += 1;
        };

        // A replaced tab can briefly coexist with another copy of its ID.
        // Row actions see both. Reconciliation keeps a single set entry.
        // A menu asking only for the count needs no sort or membership set
        // on a normal row, even with Select All.
        if ordered && (self.first.len() != self.records.len() || dense) {
            let members: HashSet<_> = ids.iter().copied().chain(focus).collect();
            for (slot, tab) in self.records.iter().enumerate() {
                if members.contains(&tab.id) {
                    emit(slot);
                }
            }
            return count;
        }

        // Resolve a small selection in time proportional to the selection,
        // even when the rest of this window has hundreds of open tabs.
        for id in ids {
            if let Some(&slot) = self.first.get(id) {
                emit(slot);
            }
        }
        if ordered {
            if let Some(&slot) = focus
                .filter(|id| !ids.contains(id))
                .and_then(|id| self.first.get(&id))
            {
                emit(slot);
            }
            if let Some(slots) = out.get_mut(..count) {
                slots.sort_unstable();
            }
        }
        count
    }

    fn range(&self, focus: Option<Id>, endpoint: Option<Id>) -> Selection {
        let Some(endpoint) = endpoint else {
            return Selection {
                first: 0,
                count: self.records.len(),
            };
        };
        let Some(&start) = focus.as_ref().and_then(|key| self.first.get(key)) else {
            return Selection::default();
        };
        let Some(&end) = self.first.get(&endpoint) else {
            return Selection::default();
        };
        Selection {
            first: start.min(end),
            count: start.abs_diff(end) + 1,
        }
    }

    fn bulk(&self, ids: &[Id], focus: Option<Id>, side: i8, out: &mut [usize]) -> Selection {
        let row = &self.records;
        if ids.is_empty() || !(-1..=1).contains(&side) {
            return Selection::default();
        }
        let mut protected: HashSet<Id> = ids.iter().copied().collect();
        let (first, candidates) = if side == 0 {
            // Close Others can put down a retained page. The host first
            // selects the surviving tab, which can reorder the front row.
            (0, 0..row.len())
        } else {
            // Use the outer ends of the selected run in display order.
            let boundary = if side < 0 {
                row.iter().position(|tab| protected.contains(&tab.id))
            } else {
                row.iter().rposition(|tab| protected.contains(&tab.id))
            };
            let Some(at) = boundary else {
                return Selection::default();
            };
            if row[at].retained {
                return Selection::default();
            }
            if let Some(id) = focus.filter(|id| self.first.contains_key(id)) {
                protected.insert(id);
            }
            (at, if side < 0 { 0..at } else { at + 1..row.len() })
        };
        // Both halves map to the first ID. Protect the active split even
        // when a menu was opened on a different, background tab.
        let partners: HashSet<_> = if side == 0 {
            HashSet::new()
        } else {
            protected
                .iter()
                .filter_map(|id| self.groups.get(id))
                .copied()
                .collect()
        };
        let mut count = 0;
        for slot in candidates {
            let tab = &row[slot];
            if protected.contains(&tab.id)
                || (side != 0
                    && (tab.retained
                        || self
                            .groups
                            .get(&tab.id)
                            .is_some_and(|id| partners.contains(id))))
            {
                continue;
            }
            if let Some(dst) = out.get_mut(count) {
                *dst = slot;
            }
            count += 1;
        }
        Selection { first, count }
    }
}

/// # Safety
/// Borrow a live window, count distinct IDs and capacity exclusive slots.
/// The host only reads the result if the full selection fit.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_picks(
    core: *const Browser,
    ids: *const Id,
    count: usize,
    with_focus: bool,
    slots: *mut usize,
    capacity: usize,
) -> usize {
    let window = unsafe { &*core };
    let ids = unsafe { read(ids, count) };
    window.front.picks(ids, window.focus, with_focus, unsafe {
        write(slots, capacity)
    })
}

/// # Safety
/// Borrow a live window and one readable ID, or null for Select All.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_range(
    core: *const Browser,
    endpoint: *const Id,
) -> Selection {
    let window = unsafe { &*core };
    window
        .front
        .range(window.focus, unsafe { endpoint.as_ref().copied() })
}

/// # Safety
/// Borrow a live window, count selected IDs and capacity exclusive slots.
/// Sealed agent sessions and calls are checked by the host at command time.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_bulk(
    core: *const Browser,
    ids: *const Id,
    count: usize,
    side: i8,
    slots: *mut usize,
    capacity: usize,
) -> Selection {
    let window = unsafe { &*core };
    let ids = unsafe { read(ids, count) };
    window
        .front
        .bulk(ids, window.focus, side, unsafe { write(slots, capacity) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::Record;
    use crate::Pair;

    fn id(i: usize) -> Id {
        (i as u128).to_le_bytes()
    }

    fn window(count: usize) -> Browser {
        let mut window = Browser::default();
        let row = (0..count)
            .map(|slot| Record {
                id: id(slot),
                slot,
                retained: slot < 2,
                ..Record::default()
            })
            .collect::<Vec<_>>();
        window.replace(false, &row);
        window
    }

    #[test]
    fn sparse_dense_and_transient_duplicate_picks_follow_display_order() {
        let mut window = window(512);
        let mut slots = vec![0; 512];
        let selected = [id(500), id(999), id(4), id(25)];
        let n = window
            .front
            .picks(&selected, Some(id(15)), true, &mut slots);
        assert_eq!(&slots[..n], &[4, 15, 25, 500]);
        assert_eq!(
            window.front.picks(&selected, Some(id(25)), true, &mut []),
            3
        );
        let n = window
            .front
            .picks(&selected, Some(id(15)), false, &mut slots);
        assert_eq!(&slots[..n], &[500, 4, 25]);
        let all = (0..512).rev().map(id).collect::<Vec<_>>();
        assert_eq!(window.front.picks(&all, Some(id(5)), true, &mut []), 512);
        let n = window.front.picks(&all, Some(id(5)), true, &mut slots);
        assert_eq!(&slots[..n], &(0..512).collect::<Vec<_>>());
        let mut row = window.front.records.clone();
        row[9].id = id(4);
        window.replace(false, &row);
        assert_eq!(window.front.picks(&[id(4)], Some(id(4)), true, &mut []), 2);
        let n = window.front.picks(&[id(4)], Some(id(4)), true, &mut slots);
        assert_eq!(&slots[..n], &[4, 9]);
        assert_eq!(window.front.picks(&[id(4)], None, false, &mut slots), 1);
    }

    #[test]
    fn reverse_shift_range_reconciles_a_removed_anchor_and_a_missing_endpoint() {
        let mut window = window(31);
        let focus = Some(id(19));
        assert_eq!(
            window.front.range(focus, Some(id(2))),
            Selection {
                first: 2,
                count: 18
            }
        );
        assert_eq!(window.front.range(focus, Some(id(90))).count, 0);
        assert!(window.splice(31, 12, 10, &[]));
        assert_eq!(window.front.range(focus, Some(id(2))).count, 0);
        assert_eq!(
            window.front.range(None, None),
            Selection {
                first: 0,
                count: 21
            }
        );
        let mut out = [0; 3];
        let n = window
            .front
            .picks(&[id(15), id(18), id(28)], focus, false, &mut out);
        assert_eq!(&out[..n], &[18]);
    }

    #[test]
    fn side_close_protects_both_splits_and_retained_boundaries() {
        let mut window = window(14);
        let pairs = [(3, 4), (6, 7), (9, 10)].map(|(a, b)| Pair {
            first: id(a),
            second: id(b),
        });
        window.splits(false, &pairs);
        let picks = [id(9), id(7), id(7)];
        let mut out = [0; 14];
        let row = &window.front;
        let plan = row.bulk(&picks, Some(id(4)), -1, &mut out);
        assert_eq!(plan.first, 7);
        assert_eq!(&out[..plan.count], &[2, 5]);
        let plan = row.bulk(&picks, Some(id(4)), 1, &mut out);
        assert_eq!(plan.first, 9);
        assert_eq!(&out[..plan.count], &[11, 12, 13]);
        assert_eq!(row.bulk(&[id(1)], None, 1, &mut out).count, 0);
        assert_eq!(row.bulk(&[id(99)], None, -1, &mut out).count, 0);
        assert_eq!(row.bulk(&[], None, 0, &mut out).count, 0);
        let plan = row.bulk(&picks, Some(id(9)), 0, &mut out);
        assert_eq!(
            &out[..plan.count],
            &[0, 1, 2, 3, 4, 5, 6, 8, 10, 11, 12, 13]
        );
    }
}
