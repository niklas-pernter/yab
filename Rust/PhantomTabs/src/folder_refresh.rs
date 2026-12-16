//! Normalize an entire sidebar refresh against one graph of live folders.
//! Slots represent object identity. A visitor can carry a different object
//! with the same persisted UUID and must never repair the local hierarchy.
use super::{read, write, Pair};
use std::collections::HashMap;

const NONE: usize = usize::MAX;
const SEVERAL: usize = usize::MAX - 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Node {
    parent: usize,
    today: bool,
    ordinary: bool,
    permanent: bool,
    live: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Member {
    id: [u8; 16],
    folder: usize,
    kept: bool,
    pin: bool,
    visitor: bool,
    bench: bool,
    unavailable: bool,
    live: bool,
    task: bool,
    detach: bool,
}

#[repr(C)]
#[derive(Default)]
pub struct Summary {
    changes: bool,
    line: bool,
    keeping: bool,
    tasks: usize,
}

// As in Nest.chain, visit from the immediate folder out, stopping at
// a cycle or the damaged-file bound. Reuse the scratch space for all tabs.
fn chain(nodes: &[Node], mut at: usize, limit: usize, path: &mut Vec<usize>) {
    path.clear();
    while let Some(node) = nodes.get(at) {
        if path.len() == limit || path.contains(&at) {
            break;
        }
        path.push(at);
        at = node.parent;
    }
}

fn hierarchy(nodes: &mut [Node], row: &[Member], depth: usize) -> bool {
    let limit = depth.saturating_mul(2).min(nodes.len());
    let mut path = Vec::with_capacity(limit);
    let mut checked = vec![false; nodes.len()];
    let mut visited = vec![false; nodes.len()];
    let mut changed = false;
    for member in row {
        let start = member.folder;
        if member.visitor || start >= nodes.len() || std::mem::replace(&mut visited[start], true) {
            continue;
        }
        chain(nodes, start, limit, &mut path);
        for &at in &path {
            if std::mem::replace(&mut checked[at], true) {
                continue;
            }
            let node = nodes[at];
            let Some(parent) = nodes.get(node.parent) else {
                continue;
            };
            let mut cut = (node.today && !node.ordinary) || node.today != parent.today;
            let mut up = node.parent;
            for _ in 0..limit {
                if cut || up == at {
                    cut = true;
                    break;
                }
                let Some(ancestor) = nodes.get(up) else {
                    break;
                };
                up = ancestor.parent;
            }
            if cut {
                nodes[at].parent = NONE;
                changed = true;
            }
        }
        if path.len() > depth {
            chain(nodes, start, limit, &mut path);
            if path.len() > depth {
                nodes[path[depth - 1]].parent = NONE;
                changed = true;
            }
        }
    }
    changed
}

fn settle(nodes: &mut [Node], row: &mut [Member], pairs: &[Pair], depth: usize) -> Summary {
    let mut result = Summary::default();
    let mut single = vec![NONE; nodes.len()];
    if !nodes.is_empty() {
        result.changes = hierarchy(nodes, row, depth.max(1));
    }
    let mut slots = HashMap::new();
    for (slot, tab) in row.iter_mut().enumerate() {
        if !pairs.is_empty() {
            slots.entry(tab.id).or_insert(slot);
        }
        if tab.visitor {
            continue;
        }
        let before = (tab.kept, tab.folder);
        tab.kept &= !(tab.pin || tab.bench || tab.unavailable);
        let folder = nodes.get(tab.folder);
        tab.detach = tab.live && (!tab.kept || !folder.is_some_and(|node| node.live));
        if let Some(node) = folder {
            if tab.kept == node.today || tab.pin || tab.bench {
                tab.folder = NONE;
            } else if node.today && !node.permanent {
                let last = &mut single[tab.folder];
                *last = if *last == NONE { slot } else { SEVERAL };
            }
        }
        result.changes |= tab.detach || before != (tab.kept, tab.folder);
    }
    for slot in single {
        if let Some(tab) = row.get_mut(slot) {
            tab.folder = NONE;
            result.changes = true;
        }
    }
    // A split belongs to the first half's final folder, including after a
    // singleton disappears. Apply in order for overlapping saved pairs.
    for pair in pairs {
        if let (Some(&a), Some(&b)) = (slots.get(&pair.first), slots.get(&pair.second)) {
            let source = row[a];
            let target = &mut row[b];
            result.changes |= target.kept != source.kept || target.folder != source.folder;
            target.kept = source.kept;
            target.folder = source.folder;
        }
    }
    for tab in row {
        result.keeping |= !tab.pin && tab.kept;
        result.line |= !tab.pin && !tab.kept;
        tab.task &= !tab.pin && !tab.kept;
        result.tasks += usize::from(tab.task);
    }
    result
}

/// # Safety
/// Borrow exclusive arrays of initialized nodes and members and a separate
/// readable pair array. Folder indices refer only to this invocation.
#[no_mangle]
pub unsafe extern "C" fn phantom_folder_settle(
    nodes: *mut Node,
    count: usize,
    row: *mut Member,
    length: usize,
    pairs: *const Pair,
    split_count: usize,
    depth: usize,
) -> Summary {
    unsafe {
        settle(
            write(nodes, count),
            write(row, length),
            read(pairs, split_count),
            depth,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(parent: usize, today: bool) -> Node {
        Node {
            parent,
            today,
            ordinary: false,
            permanent: false,
            live: false,
        }
    }

    fn member(id: u8, folder: usize) -> Member {
        Member {
            id: [id; 16],
            folder,
            ..Member::default()
        }
    }

    #[test]
    fn transient_groups_are_repaired_before_syncing_a_split() {
        let mut nodes = [folder(NONE, true), folder(NONE, false)];
        let mut row = [member(1, 0), member(2, 0), member(3, 1), member(4, 0)];
        row[0].pin = true;
        row[1].task = true;
        row[2].kept = true;
        row[3].visitor = true;
        let pair = Pair {
            first: row[2].id,
            second: row[0].id,
        };
        let plan = settle(&mut nodes, &mut row, &[pair], 5);
        assert!(plan.changes && plan.keeping && plan.line);
        assert_eq!(plan.tasks, 1);
        assert_eq!(row[0].folder, 1);
        assert!(row[0].kept);
        assert_eq!(row[1].folder, NONE);
        assert_eq!(row[3].folder, 0);
    }

    #[test]
    fn live_mark_and_search_membership_follow_ownership() {
        let mut nodes = [folder(NONE, true), folder(NONE, false)];
        nodes[0].permanent = true;
        nodes[1].live = true;
        let mut row = [member(1, 0), member(2, 1), member(3, 1)];
        for tab in &mut row[1..] {
            tab.live = true;
            tab.kept = true;
        }
        row[2].unavailable = true;
        settle(&mut nodes, &mut row, &[], 5);
        assert_eq!(row[0].folder, 0);
        assert!(!row[1].detach);
        assert!(row[2].detach && !row[2].kept);
        assert_eq!(row[2].folder, NONE);
    }

    #[test]
    fn only_local_ancestry_is_repaired() {
        let mut nodes = [folder(1, false), folder(0, false), folder(2, true)];
        let mut row = [member(1, 0), member(2, 2)];
        row[1].visitor = true;
        assert!(hierarchy(&mut nodes, &row, 5));
        assert_eq!(nodes[0].parent, NONE);
        assert_eq!(nodes[1].parent, 0);
        assert_eq!(nodes[2].parent, 2);
        let mut deep = (0..8).map(|i| folder(i + 1, false)).collect::<Vec<_>>();
        deep[7].parent = NONE;
        assert!(hierarchy(&mut deep, &row, 5));
        assert_eq!(deep[4].parent, NONE);
        assert!(!hierarchy(&mut deep, &row, 5));
    }
}
