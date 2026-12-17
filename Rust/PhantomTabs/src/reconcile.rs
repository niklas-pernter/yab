//! Restore a window's own pages against the shared list. Inputs are
//! interned for one call using the host's Unicode string equality.
use super::{read, storage::Split, write};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Item {
    key: usize,
    place: usize,
    pinned: bool,
    kept: bool,
    shared: bool,
    local_terminal: bool,
}

impl Item {
    fn retained(&self) -> bool {
        self.pinned || self.kept
    }
    fn home(&self) -> (bool, usize) {
        (self.pinned, self.place)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct Choice {
    record: usize,
    page: usize,
}

fn take(record: usize) -> Choice {
    Choice {
        record,
        page: usize::MAX,
    }
}

#[derive(Default)]
#[repr(C)]
pub struct Joined {
    count: usize,
    npairs: usize,
    keyed: usize,
    strays: usize,
    active: isize,
    selected: bool,
}

#[derive(Default)]
struct Plan {
    order: Vec<Choice>,
    pairs: Vec<Split>,
    front: Option<isize>,
    keyed: usize,
    strays: usize,
}

fn first_by_key(row: &[Item]) -> HashMap<usize, usize> {
    let mut keys = HashMap::with_capacity(row.len());
    for (i, item) in row.iter().enumerate().filter(|(_, item)| item.key != 0) {
        keys.entry(item.key).or_insert(i);
    }
    keys
}

fn mapped(p: &Split, slots: &[Option<usize>]) -> Option<Split> {
    Some(Split {
        first: slots.get(p.first as usize)?.as_ref().copied()? as isize,
        second: slots.get(p.second as usize)?.as_ref().copied()? as isize,
        share: p.share,
    })
}

struct Row<'a> {
    list: &'a [Item],
    own: &'a [Item],
    pin_pairs: &'a [Split],
    pairs: &'a [Split],
    front: Option<isize>,
}

impl Row<'_> {
    fn merge(&self, today: bool, replacing: bool) -> Plan {
        let mut plan = Plan::default();
        let keys = first_by_key(self.list);
        let mut homes = HashMap::new();
        let mut slots = vec![None; self.own.len()];
        let mut loose = Vec::new();
        for (i, entry) in self.list.iter().enumerate() {
            if !replacing {
                homes.entry(entry.home()).or_insert(i);
            }
            plan.order.push(take(i));
        }
        for (i, entry) in self.own.iter().enumerate() {
            if entry.local_terminal {
                loose.push(i);
                continue;
            }
            let listed = today || entry.retained();
            if listed || (!replacing && entry.shared) {
                if let Some(&found) = keys.get(&entry.key) {
                    slots[i] = Some(found);
                    if !replacing {
                        plan.order[found].page = i;
                    }
                    continue;
                }
            }
            if replacing {
                if !listed {
                    loose.push(i);
                }
                continue;
            }
            if entry.shared {
                continue;
            }
            // A legacy kept item can match a previous stray by home. Two
            // ordinary tabs newly shared at the same URL stay independent.
            if entry.retained() {
                if let Some(&slot) = homes.get(&entry.home()) {
                    slots[i] = Some(slot);
                    continue;
                }
                homes.insert(entry.home(), plan.order.len());
            } else if !today {
                loose.push(i);
                continue;
            } else {
                homes.entry(entry.home()).or_insert(plan.order.len());
            }
            slots[i] = Some(plan.order.len());
            plan.order.push(take(self.list.len() + i));
        }
        plan.keyed = plan.order.len();
        plan.strays = plan.keyed - self.list.len();
        for i in loose {
            slots[i] = Some(plan.order.len());
            plan.order.push(take(self.list.len() + i));
        }
        plan.front = self.front.and_then(|at| {
            if at < 0 {
                Some(at)
            } else {
                slots.get(at as usize)?.map(|i| i as isize)
            }
        });
        plan.pairs = self
            .pairs
            .iter()
            .filter_map(|p| mapped(p, &slots))
            .filter(|p| p.first != p.second)
            .collect();
        plan
    }

    fn folded_front(&self) -> Option<usize> {
        let at = self.front?;
        let n = self.list.len();
        if at < 0 {
            Some((at.unsigned_abs() - 1).min(n.checked_sub(1)?))
        } else {
            ((at as usize) < self.own.len()).then_some(n + at as usize)
        }
    }

    fn fold(&self) -> Plan {
        let n = self.list.len();
        let mut plan = Plan {
            order: (0..n + self.own.len()).map(take).collect(),
            front: self.folded_front().map(|i| i as isize),
            ..Plan::default()
        };
        plan.pairs
            .extend(self.pin_pairs.iter().copied().filter(|p| p.fits(n)));
        plan.pairs
            .extend(self.pairs.iter().filter_map(|p| p.shifted(n)));
        plan
    }

    fn recover(&self) -> Plan {
        // Keep the first slot of each identity, using the destination's
        // current metadata even after an explicit unpin in that window.
        let n = self.list.len();
        let latest = first_by_key(self.own);
        let mut plan = Plan::default();
        let mut kept = HashMap::<usize, usize>::new();
        let mut slots = Vec::with_capacity(n + self.own.len());
        for (i, entry) in self.list.iter().chain(self.own).enumerate() {
            let pos = plan.order.len();
            if entry.key != 0 {
                let slot = *kept.entry(entry.key).or_insert(pos);
                if slot != pos {
                    slots.push(Some(slot));
                    continue;
                }
            }
            slots.push(Some(pos));
            plan.order
                .push(take(latest.get(&entry.key).map_or(i, |j| n + j)));
        }
        plan.front = self
            .folded_front()
            .and_then(|i| slots[i])
            .map(|i| i as isize);
        let mut used = HashSet::new();
        // Existing destination splits win over stale copies.
        let destination = self
            .pairs
            .iter()
            .filter(|p| p.fits(self.own.len()))
            .filter_map(|p| p.shifted(n));
        let source = self.pin_pairs.iter().copied().filter(|p| p.fits(n));
        for pair in destination.chain(source).filter_map(|p| mapped(&p, &slots)) {
            if pair.first != pair.second
                && !used.contains(&pair.first)
                && !used.contains(&pair.second)
            {
                used.extend([pair.first, pair.second]);
                plan.pairs.push(pair);
            }
        }
        plan
    }

    fn separate(&self, unfold: bool, pin_pairs: bool) -> Plan {
        let mut plan = Plan::default();
        let mut slots = vec![None; self.own.len()];
        if unfold {
            for (i, _) in self.own.iter().enumerate().filter(|(_, e)| e.pinned) {
                if self.front == Some(i as isize) {
                    plan.front = Some(-1 - plan.keyed as isize);
                }
                plan.order.push(take(i));
                plan.keyed += 1;
            }
        }
        for (i, _) in self
            .own
            .iter()
            .enumerate()
            .filter(|(_, e)| e.pinned == pin_pairs)
        {
            let at = plan.order.len() - plan.keyed;
            slots[i] = Some(at);
            if self.front == Some(i as isize) {
                plan.front = Some(at as isize);
            }
            plan.order.push(take(i));
        }
        plan.pairs = self
            .pairs
            .iter()
            .filter_map(|p| mapped(p, &slots))
            .collect();
        plan
    }
}

impl Split {
    fn fits(&self, n: usize) -> bool {
        (self.first as usize) < n && (self.second as usize) < n
    }
    fn shifted(&self, by: usize) -> Option<Self> {
        Some(Self {
            first: self.first.checked_add(by as isize)?,
            second: self.second.checked_add(by as isize)?,
            share: self.share,
        })
    }
}

/// # Safety
/// Lend count records and npairs saved splits. Provide independent writable
/// buffers of count choices and npairs splits, respectively.
#[no_mangle]
pub unsafe extern "C" fn phantom_reconcile(
    mode: u8,
    today: bool,
    items: *const Item,
    count: usize,
    prefix: usize,
    pairs: *const Split,
    npairs: usize,
    pin_pairs: usize,
    active: isize,
    selected: bool,
    choices: *mut Choice,
    splits: *mut Split,
) -> Joined {
    if prefix > count || pin_pairs > npairs || (mode >= 4 && prefix != 0) {
        return Joined::default();
    }
    let (list, own) = unsafe { read(items, count) }.split_at(prefix);
    let (pin_pairs, pairs) = unsafe { read(pairs, npairs) }.split_at(pin_pairs);
    let row = Row {
        list,
        own,
        pin_pairs,
        pairs,
        front: selected.then_some(active),
    };
    let plan = match mode {
        0 | 1 => row.merge(today, mode == 1),
        2 => row.recover(),
        3 => row.fold(),
        4..=6 => row.separate(mode == 5, mode == 6),
        _ => return Joined::default(),
    };
    unsafe {
        write(choices, plan.order.len()).copy_from_slice(&plan.order);
        write(splits, plan.pairs.len()).copy_from_slice(&plan.pairs);
    }
    Joined {
        count: plan.order.len(),
        npairs: plan.pairs.len(),
        keyed: plan.keyed,
        strays: plan.strays,
        active: plan.front.unwrap_or_default(),
        selected: plan.front.is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(key: usize, place: usize, kept: bool) -> Item {
        Item {
            key,
            place,
            kept,
            ..Item::default()
        }
    }
    fn pair(first: isize, second: isize) -> Split {
        Split {
            first,
            second,
            share: 0.375,
        }
    }

    #[test]
    fn terminal_ids_stay_in_the_local_row_even_when_every_page_is_shared() {
        let own = [
            Item {
                local_terminal: true,
                ..item(1, 1, true)
            },
            Item {
                local_terminal: true,
                ..item(2, 1, false)
            },
        ];
        let row = Row {
            list: &[],
            own: &own,
            pairs: &[pair(0, 1)],
            pin_pairs: &[],
            front: Some(1),
        };
        for replacing in [true, false] {
            let result = row.merge(true, replacing);
            assert_eq!(result.keyed, 0);
            assert_eq!(result.order, [take(0), take(1)]);
            assert_eq!(result.pairs.len(), 1);
            assert_eq!(result.front, Some(1));
        }
    }

    #[test]
    fn shared_pages_keep_local_progress_and_missing_entries_drop_their_splits() {
        let base = [item(1, 10, true), item(2, 20, true)];
        let own = [
            item(3, 7, false),
            item(2, 23, true),
            item(5, 10, true),
            item(4, 11, true),
            item(6, 11, true),
            Item {
                shared: true,
                ..item(8, 9, true)
            },
        ];
        let row = Row {
            list: &base,
            own: &own,
            pairs: &[pair(1, 0), pair(3, 4), pair(2, 5)],
            pin_pairs: &[],
            front: Some(0),
        };
        let result = row.merge(false, false);
        assert_eq!(
            result.order,
            [take(0), Choice { record: 1, page: 1 }, take(5), take(2)]
        );
        assert_eq!((result.keyed, result.strays, result.front), (3, 1, Some(3)));
        assert_eq!(result.pairs, [pair(1, 3)]);
        let replaced = row.merge(false, true);
        assert_eq!(replaced.order, [take(0), take(1), take(2)]);
        assert_eq!(replaced.front, Some(2));
        assert_eq!(replaced.pairs, [pair(1, 2)]);
    }

    #[test]
    fn turning_on_sharing_never_deduplicates_two_ordinary_tabs_at_one_url() {
        let own = [item(0, 100, false), item(0, 100, false), item(3, 100, true)];
        let row = Row {
            list: &[],
            own: &own,
            pairs: &[pair(0, 1)],
            pin_pairs: &[],
            front: Some(-2),
        };
        let result = row.merge(true, false);
        assert_eq!(
            (result.keyed, result.strays, result.front),
            (2, 2, Some(-2))
        );
        assert_eq!(result.order, [take(0), take(1)]);
        assert_eq!(result.pairs, [pair(0, 1)]);
    }

    #[test]
    fn interrupted_pin_recovery_prefers_destination_page_and_split() {
        let list = [item(5, 10, true), item(6, 10, true), item(0, 10, true)];
        let own = [item(5, 11, false), item(7, 10, true), item(0, 10, true)];
        let row = Row {
            list: &list,
            own: &own,
            pairs: &[pair(0, 1), pair(0, 0), pair(-1, 0), pair(1, isize::MAX)],
            pin_pairs: &[pair(0, 1), pair(2, 8)],
            front: Some(0),
        };
        let plan = row.recover();
        assert_eq!(plan.order, [take(3), take(1), take(2), take(4), take(5)]);
        assert_eq!(plan.front, Some(0));
        assert_eq!(plan.pairs, [pair(0, 3)]);
        let folded = row.fold();
        assert_eq!(
            folded.pairs,
            [pair(0, 1), pair(3, 4), pair(3, 3), pair(2, 3)]
        );
    }

    #[test]
    fn pins_keep_separate_coordinates_and_selection() {
        let mut own = [Item::default(); 4];
        own[1].pinned = true;
        own[3].pinned = true;
        let row = Row {
            list: &[],
            own: &own,
            pairs: &[pair(1, 3), pair(0, 2), pair(1, 0)],
            pin_pairs: &[],
            front: Some(3),
        };
        let plan = row.separate(true, false);
        assert_eq!(plan.order, [take(1), take(3), take(0), take(2)]);
        assert_eq!(plan.keyed, 2);
        assert_eq!(plan.front, Some(-2));
        assert_eq!(plan.pairs, [pair(0, 1)]);
        assert_eq!(row.separate(false, true).pairs, [pair(0, 1)]);
        assert_eq!(row.separate(false, false).front, None);
    }
}
