//! A window lends IDs and ordering flags. No page references, URLs, titles,
//! private history or undo closures leave the host.
use crate::{read, write, Pair};
use std::collections::{HashMap, HashSet};

type Id = [u8; 16];

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Tab {
    id: Id,
    pin: bool,
    kept: bool,
    source: usize,
}

impl Tab {
    fn section(&self) -> usize {
        if self.pin {
            0
        } else if self.kept {
            1
        } else {
            2
        }
    }
}

#[repr(C)]
pub struct Link {
    pair: Pair,
    keep: bool,
}

fn restore(
    sources: &[Tab],
    replaced: &[Id],
    marks: &mut [Tab],
    pairs: &mut [Link],
    order: &mut [usize],
) -> usize {
    let live = sources.len() - replaced.len();
    let mut slots = HashMap::with_capacity(sources.len());
    for (i, tab) in sources.iter().enumerate() {
        slots.entry(tab.id).or_insert(i);
    }
    // A cross-profile move may reopen the tab with a different ID. A
    // surviving original wins. Resolve the new ID to a live tab if present
    // so an arrangement never replaces a running page with a stale copy.
    let aliases: HashMap<_, _> = replaced
        .iter()
        .copied()
        .zip(sources[live..].iter().map(|tab| tab.id))
        .collect();
    let mut claimed = vec![false; sources.len()];
    let mut sections: [Vec<usize>; 3] = Default::default();
    let mut restored = HashMap::new();
    for mark in marks {
        mark.source = sources.len();
        let slot = slots
            .get(&mark.id)
            .copied()
            .filter(|&i| i < live)
            .or_else(|| aliases.get(&mark.id).and_then(|id| slots.get(id)).copied());
        let Some(slot) = slot else {
            continue;
        };
        if claimed[slot] {
            continue;
        }
        claimed[slot] = true;
        mark.source = slot;
        if !pairs.is_empty() {
            restored.insert(mark.id, sources[slot].id);
        }
        sections[mark.section()].push(slot);
    }
    // New pages have no saved mark. Keep their metadata and relative order
    // after the restored members of the same section.
    for (i, tab) in sources[..live].iter().enumerate() {
        if !claimed[i] {
            sections[tab.section()].push(i);
        }
    }
    let mut count = 0;
    for section in sections {
        order[count..count + section.len()].copy_from_slice(&section);
        count += section.len();
    }

    // Repair both halves against the same resolved identities as the row.
    // A missing half, self-pair or second claim cannot form a live split.
    let mut paired = HashSet::with_capacity(2 * pairs.len());
    for link in pairs {
        link.keep = false;
        let (Some(&first), Some(&second)) = (
            restored.get(&link.pair.first),
            restored.get(&link.pair.second),
        ) else {
            continue;
        };
        if first == second || paired.contains(&first) || paired.contains(&second) {
            continue;
        }
        paired.insert(first);
        paired.insert(second);
        link.pair = Pair { first, second };
        link.keep = true;
    }
    count
}

/// # Safety
/// Lend count tabs, replacements old IDs and exclusive buffers of nmarks
/// marks, npairs links and count output slots. Replacement tabs are last.
#[no_mangle]
pub unsafe extern "C" fn phantom_undo_row(
    sources: *const Tab,
    count: usize,
    replaced: *const Id,
    replacements: usize,
    marks: *mut Tab,
    nmarks: usize,
    pairs: *mut Link,
    npairs: usize,
    order: *mut usize,
) -> usize {
    if replacements > count {
        return 0;
    }
    unsafe {
        restore(
            read(sources, count),
            read(replaced, replacements),
            write(marks, nmarks),
            write(pairs, npairs),
            write(order, count),
        )
    }
}

/// # Safety
/// Borrow n and m IDs for the call. A handoff that changed membership is
/// its own step. Reordering alone can still be undone as a drag.
#[no_mangle]
pub unsafe extern "C" fn phantom_undo_same_tabs(
    before: *const Id,
    n: usize,
    after: *const Id,
    m: usize,
) -> bool {
    let (before, after) = unsafe { (read(before, n), read(after, m)) };
    if before == after {
        return true;
    }
    let mut present: HashMap<_, _> = before.iter().map(|id| (id, false)).collect();
    for id in after {
        let Some(found) = present.get_mut(id) else {
            return false;
        };
        *found = true;
    }
    present.values().all(|found| *found)
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Step {
    end: usize,
    deadline: f64,
    closed: bool,
    expires: bool,
}

#[repr(C)]
#[derive(Debug, PartialEq)]
pub struct Choice {
    step: usize,
    ghost: usize,
}

fn pick(steps: &[Step], ids: &[Id], ghosts: &[Id], now: f64, checking: bool) -> Choice {
    let mut positions = None;
    for (i, step) in steps.iter().enumerate().rev() {
        if !step.closed {
            // Checking menu availability uses a strict future deadline.
            // Executing the command skips a step only after its deadline.
            if !step.expires || step.deadline > now || (!checking && step.deadline == now) {
                return Choice {
                    step: i,
                    ghost: ghosts.len(),
                };
            }
        } else if !ghosts.is_empty() {
            let start = if i == 0 { 0 } else { steps[i - 1].end };
            let Some(members) = ids.get(start..step.end) else {
                continue;
            };
            // Resolve a batch against Recently Closed at undo time. Reopened
            // tabs may be missing and the newest remaining member wins.
            let latest = positions.get_or_insert_with(|| {
                ghosts
                    .iter()
                    .enumerate()
                    .map(|(slot, id)| (*id, slot))
                    .collect::<HashMap<_, _>>()
            });
            if let Some(&ghost) = members.iter().filter_map(|id| latest.get(id)).max() {
                return Choice { step: i, ghost };
            }
        }
    }
    Choice {
        step: steps.len(),
        ghost: ghosts.len(),
    }
}

/// # Safety
/// Borrow nsteps descriptors, nids flattened memberships and nghosts IDs
/// in oldest-first order. No match uses nsteps / nghosts as sentinels.
#[no_mangle]
pub unsafe extern "C" fn phantom_undo_pick(
    steps: *const Step,
    nsteps: usize,
    ids: *const Id,
    nids: usize,
    ghosts: *const Id,
    nghosts: usize,
    now: f64,
    checking: bool,
) -> Choice {
    unsafe {
        pick(
            read(steps, nsteps),
            read(ids, nids),
            read(ghosts, nghosts),
            now,
            checking,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: u8, pin: bool, kept: bool) -> Tab {
        Tab {
            id: [id; 16],
            pin,
            kept,
            source: 0,
        }
    }

    fn link(a: u8, b: u8) -> Link {
        Link {
            pair: Pair {
                first: [a; 16],
                second: [b; 16],
            },
            keep: false,
        }
    }

    #[test]
    fn row_restores_sections_and_pairs_preserving_new_tabs_and_live_replacements() {
        let sources = [
            tab(20, false, false),
            tab(1, false, false),
            tab(21, false, true),
            tab(2, true, false),
            tab(22, true, false),
            tab(3, false, true),
            tab(4, false, false),
            tab(2, false, false),
            tab(5, false, false),
        ];
        let mut marks = [
            tab(1, true, false),
            tab(12, false, true),
            tab(13, false, true),
            tab(4, false, false),
            tab(15, false, false),
            tab(99, false, false),
        ];
        let mut pairs = [
            link(12, 13),
            link(4, 15),
            link(1, 99),
            link(1, 12),
            link(4, 4),
        ];
        let mut out = [0; 9];
        let n = restore(
            &sources,
            &[[12; 16], [15; 16]],
            &mut marks,
            &mut pairs,
            &mut out,
        );
        // Missing tab 13 and closed tab 99 stay gone. Live slot 3 wins
        // over its duplicate replacement. Slot 8 is a genuine new copy.
        assert_eq!(&out[..n], &[1, 4, 3, 2, 5, 6, 8, 0]);
        assert_eq!(marks.map(|m| m.source), [1, 3, 9, 6, 8, 9]);
        assert_eq!(
            pairs.iter().map(|p| p.keep).collect::<Vec<_>>(),
            [false, true, false, true, false]
        );
        assert_eq!(pairs[1].pair.second, [5; 16]);
        assert_eq!(pairs[3].pair.second, [2; 16]);
    }

    #[test]
    fn replacements_cannot_duplicate_a_live_page_or_steal_an_original() {
        let sources = [1, 2, 3, 2, 3, 3].map(|id| tab(id, false, false));
        let mut marks = [1, 8, 9].map(|id| tab(id, false, false));
        let mut out = [0; 6];
        let n = restore(
            &sources,
            &[[1; 16], [8; 16], [9; 16]],
            &mut marks,
            &mut [],
            &mut out,
        );
        assert_eq!(&out[..n], &[0, 2, 1]);
        assert_eq!(marks.map(|m| m.source), [0, 2, 6]);
    }

    #[test]
    fn picks_newest_remaining_ghost_skipping_stale_and_expired_steps() {
        let steps = [
            Step::default(),
            Step {
                end: 3,
                closed: true,
                ..Step::default()
            },
            Step {
                end: 4,
                closed: true,
                ..Step::default()
            },
            Step {
                end: 4,
                deadline: 1.,
                expires: true,
                ..Step::default()
            },
        ];
        let ids = [[2; 16], [1; 16], [3; 16], [4; 16]];
        let ghosts = [[1; 16], [9; 16], [2; 16]];
        assert_eq!(
            pick(&steps, &ids, &ghosts, 2., false),
            Choice { step: 1, ghost: 2 }
        );
        assert_eq!(
            pick(&steps, &ids, &[], 2., false),
            Choice { step: 0, ghost: 0 }
        );
        assert_eq!(pick(&steps, &ids, &ghosts, 1., false).step, 3);
        assert_eq!(pick(&steps, &ids, &ghosts, 1., true).step, 1);
        assert_eq!(pick(&steps[1..], &ids, &[], 3., false).step, 3);
    }

    #[test]
    fn drag_allows_reorders_but_not_handoffs() {
        let row = [[0; 16], [1; 16], [2; 16]];
        let reversed = [[2; 16], [1; 16], [0; 16]];
        let different = [[0; 16], [1; 16], [3; 16]];
        assert!(unsafe { phantom_undo_same_tabs(row.as_ptr(), 3, reversed.as_ptr(), 3) });
        assert!(!unsafe { phantom_undo_same_tabs(row.as_ptr(), 3, different.as_ptr(), 3) });
        assert!(!unsafe { phantom_undo_same_tabs(row.as_ptr(), 3, row.as_ptr(), 2) });
    }
}
