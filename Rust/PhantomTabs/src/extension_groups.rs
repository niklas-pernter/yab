//! chrome.tabGroups uses visible positions for delivery, stable tab UUIDs
//! for membership, and only the foreground row to detect relative moves.
use super::{read, write};
use std::collections::{HashMap, HashSet};

type Id = [u8; 16];
type Group = isize;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Member {
    tab: Id,
    group: Group,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Change {
    slot: usize,
    group: Group,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    group: Group,
    kind: u8,
}

fn order(members: &[Group]) -> Vec<Group> {
    let mut seen = HashSet::new();
    members
        .iter()
        .copied()
        .filter(|&id| id != -1 && seen.insert(id))
        .collect()
}

// chrome.tabGroups.onMoved names groups outside the longest increasing
// subsequence of surviving old positions. A single drag over many groups
// yields one event. Preserve the original lower-bound tie breaking.
fn moved(before: &[Group], after: &[Group]) -> Vec<Group> {
    if before == after {
        return Vec::new();
    }
    let mut positions = HashMap::with_capacity(before.len());
    for (slot, &id) in before.iter().enumerate() {
        positions.entry(id).or_insert(slot);
    }
    let common: Vec<_> = after
        .iter()
        .filter_map(|&id| positions.get(&id).map(|&old| (id, old)))
        .collect();
    if common.windows(2).all(|p| p[0].1 <= p[1].1) {
        return Vec::new();
    }
    let mut tails: Vec<usize> = Vec::new();
    let mut parent = vec![usize::MAX; common.len()];
    for (i, &(_, old)) in common.iter().enumerate() {
        let at = tails.partition_point(|&t| common[t].1 < old);
        if at > 0 {
            parent[i] = tails[at - 1];
        }
        if at == tails.len() {
            tails.push(i)
        } else {
            tails[at] = i
        }
    }
    let mut stay = vec![false; common.len()];
    let mut cursor = tails.last().copied().unwrap_or(usize::MAX);
    while cursor != usize::MAX {
        stay[cursor] = true;
        cursor = parent[cursor];
    }
    common
        .iter()
        .enumerate()
        .filter_map(|(i, &(id, _))| (!stay[i]).then_some(id))
        .collect()
}

fn by_tab(row: &[Member]) -> HashMap<Id, Group> {
    let mut map = HashMap::with_capacity(row.len());
    for item in row {
        map.entry(item.tab).or_insert(item.group);
    }
    map
}

fn regrouped(before: &HashMap<Id, Group>, row: &[Member], changes: &mut Vec<Change>) {
    for (slot, item) in row.iter().enumerate() {
        if before.get(&item.tab).copied().unwrap_or(-1) != item.group {
            changes.push(Change {
                slot,
                group: item.group,
            });
        }
    }
}

#[derive(Default)]
pub struct Groups {
    row: Vec<Member>,
    foreground: usize,
    by_tab: HashMap<Id, Group>,
    all: Vec<Group>,
    visible: Vec<Group>,
    events: Vec<Event>,
    changes: Vec<Change>,
}

impl Groups {
    fn update(&mut self, row: &[Member], visible: usize, updated: &[Group], called: Group) -> bool {
        self.events.clear();
        self.changes.clear();
        if updated.is_empty() && self.row == row && visible == self.foreground {
            return false;
        }
        let members: Vec<_> = row.iter().map(|m| m.group).collect();
        let next = by_tab(row);
        if next.len() != row.len() {
            // The first instance of a duplicated UUID owns its association.
            let mut normalized = row.to_vec();
            for item in &mut normalized {
                item.group = next[&item.tab];
            }
            regrouped(&self.by_tab, &normalized, &mut self.changes);
        } else {
            regrouped(&self.by_tab, row, &mut self.changes);
        }
        let front = order(&members[..visible.min(members.len())]);
        let mut moved = moved(&self.visible, &front);
        if !moved.is_empty() && called != -1 && self.visible.contains(&called) {
            moved.clear();
            moved.push(called);
        }
        let unchanged = self.row.iter().map(|m| m.group).eq(members.iter().copied())
            && updated.is_empty()
            && self.changes.is_empty()
            && moved.is_empty();
        // A space switch can move the boundary between foreground and
        // parked groups without changing the combined sequence. The
        // next move must compare only groups that stayed on screen.
        self.row.clear();
        self.row.extend_from_slice(row);
        self.foreground = visible;
        self.visible = front;
        self.by_tab = next;
        if unchanged {
            return false;
        }
        let all = order(&members);
        let old: HashSet<_> = self.all.iter().copied().collect();
        let new: HashSet<_> = all.iter().copied().collect();
        let updates: HashSet<_> = updated.iter().copied().collect();
        for &group in &all {
            if !old.contains(&group) {
                self.events.push(Event { group, kind: 0 });
                self.events.push(Event { group, kind: 1 });
            } else if updates.contains(&group) {
                self.events.push(Event { group, kind: 1 });
            }
        }
        for &group in &self.all {
            if !new.contains(&group) {
                self.events.push(Event { group, kind: 2 });
            }
        }
        for group in moved {
            if new.contains(&group) {
                self.events.push(Event { group, kind: 3 });
            }
        }
        self.all = all;
        true
    }
}

#[repr(C)]
pub struct Delta {
    events: *const Event,
    count: usize,
    changes: *const Change,
    changed: usize,
    notify: bool,
}

#[no_mangle]
pub extern "C" fn phantom_ext_groups_new() -> *mut Groups {
    Box::into_raw(Box::new(Groups::default()))
}

/// # Safety
/// Free a live group observer at most once after its last use.
#[no_mangle]
pub unsafe extern "C" fn phantom_ext_groups_free(groups: *mut Groups) {
    if !groups.is_null() {
        drop(unsafe { Box::from_raw(groups) });
    }
}

/// # Safety
/// Lend one exclusive observer and initialized, disjoint buffers. Returned
/// slices belong to the observer until its next update or destruction.
#[no_mangle]
pub unsafe extern "C" fn phantom_ext_groups_diff(
    groups: *mut Groups,
    row: *const Member,
    count: usize,
    visible: usize,
    updated: *const Group,
    nupdated: usize,
    called: Group,
) -> Delta {
    let groups = unsafe { &mut *groups };
    let notify = groups.update(
        unsafe { read(row, count) },
        visible,
        unsafe { read(updated, nupdated) },
        called,
    );
    Delta {
        events: groups.events.as_ptr(),
        count: groups.events.len(),
        changes: groups.changes.as_ptr(),
        changed: groups.changes.len(),
        notify,
    }
}

/// # Safety
/// Lend count input groups and count exclusive output slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_ext_group_order(
    row: *const Group,
    count: usize,
    out: *mut Group,
) -> usize {
    let result = order(unsafe { read(row, count) });
    unsafe { write(out, result.len()) }.copy_from_slice(&result);
    result.len()
}

/// # Safety
/// Lend the two orders and new_count exclusive output slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_ext_group_moves(
    old: *const Group,
    old_count: usize,
    new: *const Group,
    new_count: usize,
    out: *mut Group,
) -> usize {
    let result = moved(unsafe { read(old, old_count) }, unsafe {
        read(new, new_count)
    });
    unsafe { write(out, result.len()) }.copy_from_slice(&result);
    result.len()
}

/// # Safety
/// Lend the two membership snapshots and new_count exclusive change slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_ext_regrouped(
    old: *const Member,
    old_count: usize,
    new: *const Member,
    new_count: usize,
    out: *mut Change,
) -> usize {
    let mut changes = Vec::new();
    regrouped(
        &by_tab(unsafe { read(old, old_count) }),
        unsafe { read(new, new_count) },
        &mut changes,
    );
    unsafe { write(out, changes.len()) }.copy_from_slice(&changes);
    changes.len()
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Slot {
    folder: Id,
    filed: bool,
    pin: bool,
    kept: bool,
    member: bool,
}

fn place(row: &[Slot], index: isize, kind: u8, order: &mut [usize]) -> isize {
    let pins = row.iter().filter(|t| t.pin).count();
    let remaining = |t: &&Slot| !t.pin && !t.member;
    let kept = row.iter().filter(remaining).filter(|t| t.kept).count();
    if kind == 2 {
        return if index < 0 {
            kept
        } else {
            (index as usize).saturating_sub(pins).min(kept)
        } as isize;
    }
    let rest: Vec<_> = row
        .iter()
        .enumerate()
        .filter_map(|(i, t)| (!t.pin && !t.member).then_some(i))
        .collect();
    if kind == 1 && rest.len() + pins == row.len() {
        return -2;
    }
    let at = if index < 0 {
        rest.len()
    } else {
        (index as usize).clamp(kept, rest.len())
    };
    if at > 0 && at < rest.len() {
        let before = row[rest[at - 1]];
        let after = row[rest[at]];
        if before.filed && after.filed && before.folder == after.folder {
            return -1;
        }
    }
    if kind == 1 {
        let pins = row
            .iter()
            .enumerate()
            .filter_map(|(i, t)| t.pin.then_some(i));
        let members = row
            .iter()
            .enumerate()
            .filter_map(|(i, t)| (t.member && !t.pin).then_some(i));
        for (dst, slot) in order.iter_mut().zip(
            pins.chain(rest[..at].iter().copied())
                .chain(members)
                .chain(rest[at..].iter().copied()),
        ) {
            *dst = slot;
        }
    }
    at as isize
}

/// # Safety
/// Lend count readable slots, plus count exclusive output slots for kind 1.
#[no_mangle]
pub unsafe extern "C" fn phantom_ext_group_place(
    row: *const Slot,
    count: usize,
    index: isize,
    kind: u8,
    out: *mut usize,
) -> isize {
    let slots = unsafe { write(out, if kind == 1 { count } else { 0 }) };
    place(unsafe { read(row, count) }, index, kind, slots)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(tab: u8, group: Group) -> Member {
        Member {
            tab: [tab; 16],
            group,
        }
    }

    #[test]
    fn membership_follows_identity_and_creation_precedes_update() {
        let mut tracker = Groups::default();
        let before = [member(1, 10), member(2, -1)];
        assert!(tracker.update(&before, 2, &[10], -1));
        assert_eq!(
            tracker.events,
            [Event { group: 10, kind: 0 }, Event { group: 10, kind: 1 }]
        );
        assert_eq!(tracker.changes, [Change { slot: 0, group: 10 }]);
        assert!(!tracker.update(&before, 2, &[], -1));
        assert!(tracker.changes.is_empty() && tracker.events.is_empty());
        assert!(tracker.update(&[before[1], before[0]], 2, &[], -1));
        assert!(tracker.changes.is_empty() && tracker.events.is_empty());
        assert!(tracker.update(&[member(2, 20), member(1, -1)], 2, &[20], -1));
        assert_eq!(
            tracker.events,
            [
                Event { group: 20, kind: 0 },
                Event { group: 20, kind: 1 },
                Event { group: 10, kind: 2 }
            ]
        );
        assert_eq!(
            tracker.changes,
            [Change { slot: 0, group: 20 }, Change { slot: 1, group: -1 }]
        );
    }

    #[test]
    fn parked_order_never_generates_moves_but_an_explicit_call_wins_a_tie() {
        let mut tracker = Groups::default();
        let [a, b, c, d] = [member(1, 1), member(2, 2), member(3, 3), member(4, 4)];
        tracker.update(&[a, b, c, d], 2, &[], -1);
        assert!(tracker.update(&[a, b, d, c], 2, &[], -1));
        assert!(tracker.events.is_empty() && tracker.changes.is_empty());
        assert!(tracker.update(&[b, a, d, c], 2, &[3], 1));
        assert_eq!(
            tracker.events,
            [Event { group: 3, kind: 1 }, Event { group: 1, kind: 3 }]
        );
        assert!(tracker.changes.is_empty());
        assert!(tracker.update(&[b, a, d, c], 2, &[4], -1));
        assert_eq!(tracker.events, [Event { group: 4, kind: 1 }]);
    }

    #[test]
    fn a_silent_change_of_space_updates_the_movement_baseline() {
        let mut tracker = Groups::default();
        let [a, b, c] = [member(1, 1), member(2, 2), member(3, 3)];
        assert!(tracker.update(&[a, b, c], 3, &[], -1));
        assert!(!tracker.update(&[a, b, c], 1, &[], -1));
        assert!(tracker.update(&[a, c, b], 3, &[], -1));
        assert!(tracker.events.is_empty());
        assert!(tracker.changes.is_empty());
    }

    #[test]
    fn long_drag_notifies_only_the_group_that_crossed_the_row() {
        let before: Vec<_> = (1..=512).collect();
        let mut after = before.clone();
        after.rotate_left(1);
        after.insert(64, 900);
        after.remove(42);
        assert_eq!(moved(&before, &after), [1]);
        assert_eq!(moved(&[1, 2, 3], &[3, 2, 1]), [3, 2]);
        assert_eq!(order(&[-1, 2, 3, 2, 5, -1, 3]), [2, 3, 5]);
    }

    #[test]
    fn duplicate_tab_ids_use_the_first_association_in_both_snapshots() {
        let mut tracker = Groups::default();
        assert!(tracker.update(&[member(1, 2), member(1, 3)], 2, &[], -1));
        assert_eq!(
            tracker.changes,
            [Change { slot: 0, group: 2 }, Change { slot: 1, group: 2 }]
        );
        assert!(tracker.update(&[member(1, 2)], 1, &[], -1));
        assert!(tracker.changes.is_empty());
    }

    #[test]
    fn placement_respects_pins_kept_boundaries_and_folder_runs() {
        let empty = Slot::default();
        let pin = Slot { pin: true, ..empty };
        let kept = Slot {
            kept: true,
            ..empty
        };
        let grouped = Slot {
            filed: true,
            folder: [1; 16],
            ..empty
        };
        let moving = Slot {
            member: true,
            ..empty
        };
        let row = [pin, kept, moving, grouped, grouped, moving];
        let mut order = [usize::MAX; 6];
        assert_eq!(place(&row, 2, 1, &mut order), -1);
        assert_eq!(order, [usize::MAX; 6]);
        assert_eq!(place(&row, -1, 1, &mut order), 3);
        assert_eq!(order, [0, 1, 3, 4, 2, 5]);
        assert_eq!(place(&row, 0, 1, &mut order), 1);
        assert_eq!(order, [0, 1, 2, 5, 3, 4]);
        assert_eq!(place(&row, -1, 2, &mut []), 1);
        assert_eq!(place(&row, 0, 2, &mut []), 0);
        assert_eq!(place(&[kept, empty], 0, 1, &mut [0; 2]), -2);
    }
}
