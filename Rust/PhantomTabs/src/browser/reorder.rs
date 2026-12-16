//! Reorder a warm front row without rebuilding records from native tabs.
//! Identity tokens are borrowed for this edit only. Neither a replacement
//! with a reused UUID nor a temporary duplicate can inherit a registration.
use super::{Browser, Id, Rank};
use crate::read;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Move {
    id: Id,
    outgoing: usize,
    incoming: usize,
}

// The lists of shared pins and active shells are sparse, in display order.
fn remap(slots: &mut [usize], start: usize, to: &[usize]) {
    let begin = slots.partition_point(|&slot| slot < start);
    let end = slots.partition_point(|&slot| slot < start + to.len());
    let section = &mut slots[begin..end];
    for slot in section.iter_mut() {
        *slot = start + to[*slot - start];
    }
    section.sort_unstable();
}

impl Browser {
    fn reorder(&mut self, total: usize, start: usize, moves: &[Move]) -> bool {
        let pool = &mut self.front;
        if pool.records.len() != total
            || pool.first.len() != total
            || start > total
            || moves.len() > total - start
        {
            return false;
        }
        // Validate the complete permutation before touching any index.
        let mut to = vec![usize::MAX; moves.len()];
        for (target, entry) in moves.iter().enumerate() {
            let Some(&origin) = pool.first.get(&entry.id) else {
                return false;
            };
            let Some(source) = origin.checked_sub(start).filter(|&i| i < moves.len()) else {
                return false;
            };
            if to[source] != usize::MAX || moves[source].outgoing != entry.incoming {
                return false;
            }
            to[source] = target;
        }
        let row = &mut pool.records[start..start + moves.len()];
        for (i, tab) in row.iter().enumerate() {
            if to[i] == i {
                continue;
            }
            pool.pages.relocate(tab.page, tab.slot, start + to[i]);
            self.sleep.remove(tab, false, tab.slot);
            pool.recent.remove(&Rank {
                touched: tab.touched,
                parked: false,
                offset: tab.slot,
            });
        }
        remap(&mut self.shared, start, &to);
        remap(&mut pool.activity, start, &to);
        // Resolve each cycle in place. A record's old slot travels with
        // it, so stationary records need no page, opener or clock updates.
        for i in 0..to.len() {
            while to[i] != i {
                let other = to[i];
                row.swap(i, other);
                to.swap(i, other);
            }
        }
        for (i, tab) in row.iter_mut().enumerate() {
            let slot = start + i;
            if tab.slot == slot {
                continue;
            }
            tab.slot = slot;
            pool.first.insert(tab.id, slot);
            self.sleep.insert(tab, false, slot);
            pool.recent.insert(Rank {
                touched: tab.touched,
                parked: false,
                offset: slot,
            });
        }
        self.grid = None;
        true
    }
}

/// # Safety
/// Pass a live window under exclusive access and the matching row slice.
/// Outgoing and incoming tokens identify the same objects across both rows.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_reorder(
    core: &mut Browser,
    total: usize,
    start: usize,
    moves: *const Move,
    count: usize,
) -> bool {
    core.reorder(total, start, unsafe { read(moves, count) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::{phantom_core_touch, IdWrapper, Record};

    fn record(i: usize) -> Record {
        Record {
            id: [i as u8; 16],
            slot: i,
            touched: (i % 3) as f64,
            awake: (i % 2) as f64,
            page: 100 + i,
            shared: i % 2 == 0,
            shell: i == 1,
            agent: i == 3,
            has_opener: i == 1,
            opener: [4; 16],
            ..Record::default()
        }
    }

    fn movement(old: usize, incoming: usize) -> Move {
        Move {
            id: [incoming as u8; 16],
            outgoing: 1000 + old,
            incoming: 1000 + incoming,
        }
    }

    #[test]
    fn a_cycle_preserves_unchanged_neighbors_and_registered_visits() {
        let row: Vec<_> = (0..8).map(record).collect();
        let mut core = Browser::default();
        core.replace(false, &row);
        let moves = [
            movement(1, 4),
            movement(2, 1),
            movement(3, 3),
            movement(4, 2),
        ];
        assert!(core.reorder(8, 1, &moves));
        assert_eq!(core.shared, [0, 1, 4, 6]);
        assert_eq!(core.front.activity, [2, 3]);
        assert_eq!(core.front.first[&row[1].id], 2);
        assert_eq!(core.front.records[2].page, 101);
        assert_eq!(core.front.records[5].id, row[5].id);
        assert_eq!(core.front.recent.len(), 8);
        assert!(unsafe {
            phantom_core_touch(
                &mut core,
                false,
                1,
                0,
                1,
                IdWrapper { bytes: row[1].id },
                200.,
                300.,
            )
        });
        assert_eq!(core.front.recent.first().unwrap().offset, 2);
        assert_eq!(core.front.records[2].awake, 300.);
        assert!(core.splice(8, 2, 1, &[]));
        assert_eq!(core.front.activity, [2]);
    }

    #[test]
    fn moving_tabs_during_page_transfers_matches_a_full_rebuild() {
        use crate::browser::{owners::phantom_core_page, sleep::phantom_core_due, Hit};
        use std::ptr::null;

        const TABS: usize = 6;
        let due = |core: &Browser| {
            let mut hits = [Hit::default(); TABS + 1];
            let count = unsafe {
                phantom_core_due(
                    core,
                    1.,
                    1.,
                    false,
                    null(),
                    0,
                    null(),
                    0,
                    hits.as_mut_ptr(),
                    hits.len(),
                )
            };
            (count, hits)
        };
        let check = |core: &Browser, row: &mut [Record]| {
            for (slot, tab) in row.iter_mut().enumerate() {
                tab.slot = slot;
            }
            let mut rebuilt = Browser::default();
            rebuilt.replace(false, row);
            assert_eq!(core.front.first, rebuilt.front.first);
            assert_eq!(core.front.activity, rebuilt.front.activity);
            assert_eq!(core.shared, rebuilt.shared);
            assert!(core.front.recent == rebuilt.front.recent);
            assert_eq!(due(core), due(&rebuilt));
            for original in (0..TABS).map(record) {
                let owner =
                    |window: &Browser| unsafe { phantom_core_page(window, false, original.page) };
                assert_eq!(owner(core), owner(&rebuilt));
                let slot = original.slot;
                assert_eq!(
                    core.registration(false, slot, 0, slot, original.id),
                    rebuilt.front.first.get(&original.id).copied()
                );
            }
        };

        let mut row: Vec<_> = (0..TABS).map(record).collect();
        let mut core = Browser::default();
        core.replace(false, &row);
        for (step, (start, end)) in [(1, 4), (0, 3), (0, TABS)].into_iter().enumerate() {
            // Move the original past its temporary co-owner, then detach the copy.
            let copy = Record {
                slot: start,
                page: row[end - 1].page,
                ..record(TABS + step)
            };
            assert!(core.splice(row.len(), start, 0, &[copy]));
            row.insert(start, copy);
            check(&core, &mut row);

            let before = row[start..=end].to_vec();
            row[start..=end].rotate_right(1);
            let moves: Vec<_> = before
                .iter()
                .zip(&row[start..=end])
                .map(|(old, new)| movement(old.id[0] as usize, new.id[0] as usize))
                .collect();
            assert!(core.reorder(row.len(), start, &moves));
            check(&core, &mut row);

            assert!(core.splice(row.len(), start + 1, 1, &[]));
            row.remove(start + 1);
            check(&core, &mut row);
        }
    }

    #[test]
    fn replacement_duplicates_and_foreign_slots_cannot_partially_change_a_row() {
        let row: Vec<_> = (0..4).map(record).collect();
        let mut core = Browser::default();
        core.replace(false, &row);
        let replaced = Move {
            incoming: 9999,
            ..movement(2, 1)
        };
        for second in [replaced, movement(2, 2), movement(2, 3)] {
            assert!(!core.reorder(4, 1, &[movement(1, 2), second]));
            assert_eq!(core.front.records[1].id, row[1].id);
            assert_eq!(core.front.activity, [1, 3]);
            assert_eq!(core.front.first[&row[2].id], 2);
            assert_eq!(core.front.recent.len(), 4);
        }
    }
}
