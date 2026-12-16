//! Stable folder runs and disclosure for a window. Each distinct path is
//! assembled once by the host. All paths are root first and bounded by Nest.
use super::{read, write};
use std::collections::HashMap;
type Id = [u8; 16];

#[repr(C)]
#[derive(Default, Clone, Copy, PartialEq)]
pub struct TreeTab {
    id: Id,
    start: usize,
    length: usize,
    pin: bool,
    shared: bool,
    kept: bool,
    visiting: bool,
}
impl TreeTab {
    fn path<'a>(&self, paths: &'a [usize]) -> Option<&'a [usize]> {
        paths.get(self.start..self.start.checked_add(self.length)?)
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Run {
    pub(super) folder: usize,
    pub(super) start: usize,
    pub(super) length: usize,
}

// Count, prefix sum, fill. The result is one flat member buffer in the
// original order and one range per folder in first-encounter order.
fn nests(
    tabs: &[TreeTab],
    paths: &[usize],
    runs: &mut [Run],
    members: &mut [usize],
) -> Option<usize> {
    let mut by_folder = vec![None; runs.len()];
    let mut used = 0;
    let local = || {
        tabs.iter()
            .enumerate()
            .filter(|(_, tab)| !tab.visiting && tab.length != 0)
    };
    for (_, tab) in local() {
        for &folder in tab.path(paths)? {
            let r = *by_folder.get_mut(folder)?.get_or_insert_with(|| {
                runs[used] = Run {
                    folder,
                    ..Default::default()
                };
                used += 1;
                used - 1
            });
            runs[r].length += 1;
        }
    }
    let mut total = 0usize;
    for r in &mut runs[..used] {
        r.start = total;
        total = total.checked_add(r.length)?;
        r.length = 0;
    }
    if total > members.len() {
        return None;
    }
    for (slot, tab) in local() {
        for &folder in tab.path(paths)? {
            let r = &mut runs[by_folder[folder]?];
            members[r.start + r.length] = slot;
            r.length += 1;
        }
    }
    Some(used)
}

/// # Safety
/// Pass count tabs and npaths path components. The two disjoint exclusive
/// outputs must hold nfolders runs and capacity tab slots, respectively.
#[no_mangle]
pub unsafe extern "C" fn phantom_nests(
    tabs: *const TreeTab,
    count: usize,
    paths: *const usize,
    npaths: usize,
    runs: *mut Run,
    nfolders: usize,
    members: *mut usize,
    capacity: usize,
) -> usize {
    unsafe {
        nests(
            read(tabs, count),
            read(paths, npaths),
            write(runs, nfolders),
            write(members, capacity),
        )
        .unwrap_or(0)
    }
}

#[derive(Clone, Copy)]
enum Entry {
    Tab(usize),
    Folder(usize),
}

// Each child joins its parent at the first encounter, even if other tabs
// of that child won't arrive until much later. Two roots keep today's runs
// separate from the kept ones. Use a stack so traversal cannot recurse.
fn gather(row: &[TreeTab], paths: &[usize], tasks: &[Id], order: &mut [usize]) -> Option<bool> {
    let mut children = vec![Vec::new(), Vec::new()];
    let mut branches = HashMap::new();
    let mut task_order = HashMap::with_capacity(tasks.len());
    for (slot, &id) in tasks.iter().enumerate() {
        task_order.entry(id).or_insert(slot);
    }
    let mut tail = vec![None; tasks.len()];
    let mut pins = Vec::new();
    let mut out = 0;
    for (slot, tab) in row.iter().enumerate() {
        if tab.pin {
            if tab.shared {
                order[out] = slot;
                out += 1;
            } else {
                pins.push(slot);
            }
            continue;
        }
        if !tab.kept {
            if let Some(&i) = task_order.get(&tab.id) {
                if tail[i].replace(slot).is_some() {
                    return None;
                }
                continue;
            }
        }
        let mut parent = usize::from(!tab.kept);
        for &folder in tab.path(paths)? {
            parent = *branches.entry((parent, folder)).or_insert_with(|| {
                let index = children.len();
                children.push(Vec::new());
                children[parent].push(Entry::Folder(index));
                index
            });
        }
        children[parent].push(Entry::Tab(slot));
    }
    order[out..out + pins.len()].copy_from_slice(&pins);
    out += pins.len();
    let pin_count = out;
    let mut stack = vec![Entry::Folder(1), Entry::Folder(0)];
    while let Some(next) = stack.pop() {
        match next {
            Entry::Folder(i) => stack.extend(children[i].iter().rev()),
            Entry::Tab(i) => {
                order[out] = i;
                out += 1;
            }
        }
    }
    for slot in tail.into_iter().flatten() {
        order[out] = slot;
        out += 1;
    }
    // Interleaved pins in a transient drag are left alone when the relative
    // order of pins and loose tabs is unchanged.
    Some(!order[..pin_count].is_sorted() || !order[pin_count..].is_sorted())
}

// One bounded plan per window. Compare values rather than a hash so
// equal folder IDs with changed ancestry cannot reuse stale positions.
#[derive(Default)]
pub(super) struct FolderPlan {
    row: Vec<TreeTab>,
    paths: Vec<usize>,
    tasks: Vec<Id>,
    order: Vec<usize>,
    changed: bool,
}

impl FolderPlan {
    fn apply(&mut self, row: &[TreeTab], paths: &[usize], tasks: &[Id], out: &mut [usize]) -> bool {
        if self.row != row || self.paths != paths || self.tasks != tasks {
            self.row = row.to_vec();
            self.paths = paths.to_vec();
            self.tasks = tasks.to_vec();
            self.order.resize(row.len(), 0);
            self.changed = gather(row, paths, tasks, &mut self.order).unwrap_or(false);
        }
        if self.changed {
            out.copy_from_slice(&self.order);
        }
        self.changed
    }
}

/// # Safety
/// Exclusive live window, count tabs, npaths path components, ntasks
/// IDs and an independent writable output of count slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_core_gather(
    core: *mut super::browser::Browser,
    tabs: *const TreeTab,
    count: usize,
    paths: *const usize,
    npaths: usize,
    tasks: *const Id,
    ntasks: usize,
    order: *mut usize,
) -> bool {
    unsafe {
        (*core).folders.apply(
            read(tabs, count),
            read(paths, npaths),
            read(tasks, ntasks),
            write(order, count),
        )
    }
}

/// # Safety
/// Pass count tabs, npaths path components, ntasks IDs and an exclusive
/// output of count slots. False leaves the current row unchanged.
#[no_mangle]
pub unsafe extern "C" fn phantom_gather(
    tabs: *const TreeTab,
    count: usize,
    paths: *const usize,
    npaths: usize,
    tasks: *const Id,
    ntasks: usize,
    order: *mut usize,
) -> bool {
    unsafe {
        gather(
            read(tabs, count),
            read(paths, npaths),
            read(tasks, ntasks),
            write(order, count),
        )
        .unwrap_or(false)
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Branch {
    depth: usize,
    count: usize,
    visible: usize,
    open: bool,
    folding: bool,
    carried: bool,
    head: bool,
}
#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Leaf {
    id: Id,
    order: usize,
    asking: bool,
    awake: bool,
    focused: bool,
    suppressed: bool,
    owner: bool,
    shown: bool,
    listed: bool,
}

// Branches are in display order. Their flattened paths include the folder
// itself. A missing ancestor suppresses its children's header but doesn't
// hide the members of an otherwise open subtree.
fn layout(branches: &mut [Branch], paths: &[usize], leaves: &mut [Leaf]) -> Option<usize> {
    let mut owners = HashMap::<Id, (usize, bool)>::new();
    let mut rest = &*leaves;
    for (index, folder) in branches.iter().enumerate() {
        let (members, remaining) = rest.split_at_checked(folder.count)?;
        rest = remaining;
        for leaf in members {
            let entry = owners.entry(leaf.id).or_insert((index, false));
            if branches[entry.0].depth < folder.depth {
                entry.0 = index;
            }
            entry.1 |= leaf.asking;
        }
    }
    if !rest.is_empty() {
        return None;
    }
    let mut turns = vec![0; branches.len()];
    let mut hidden = 0;
    let mut remaining = leaves;
    let mut paths = paths;
    for i in 0..branches.len() {
        let folder = branches[i];
        let (path, tail) = paths.split_at_checked(folder.depth)?;
        paths = tail;
        let mut top = None;
        let mut visible = 0;
        let mut open = true;
        let mut carried = false;
        let mut folding = false;
        let mut head = true;
        for (level, &at) in path.iter().enumerate() {
            let Some(up) = branches.get(at) else {
                head = false;
                continue;
            };
            top.get_or_insert(at);
            if open {
                visible += 1;
            }
            open &= up.open && !up.carried;
            carried |= up.carried;
            folding |= up.folding;
            if level + 1 < path.len() {
                head &= open;
            }
        }
        branches[i].head = head;
        branches[i].visible = visible;
        let turn = &mut turns[top.unwrap_or(i)];
        let (members, rest) = remaining.split_at_mut(folder.count);
        remaining = rest;
        for leaf in members {
            let &(owner, asking) = owners.get(&leaf.id)?;
            leaf.owner = owner == i;
            if !leaf.owner {
                continue;
            }
            let peeking = !leaf.suppressed && (leaf.focused || leaf.awake);
            leaf.shown = !carried && (open || asking || peeking);
            leaf.listed = leaf.shown || folding;
            if leaf.shown {
                leaf.order = *turn;
                *turn += 1;
            } else {
                leaf.order = 0;
                hidden += 1;
            }
        }
    }
    paths.is_empty().then_some(hidden)
}

/// # Safety
/// Lend nbranches exclusive branches, npaths readable indices and nleaves
/// exclusive memberships. Missing ancestors are encoded as nbranches.
#[no_mangle]
pub unsafe extern "C" fn phantom_layout(
    branches: *mut Branch,
    nbranches: usize,
    paths: *const usize,
    npaths: usize,
    leaves: *mut Leaf,
    nleaves: usize,
) -> usize {
    unsafe {
        layout(
            write(branches, nbranches),
            read(paths, npaths),
            write(leaves, nleaves),
        )
        .unwrap_or(nleaves + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: u8, start: usize, length: usize) -> TreeTab {
        TreeTab {
            id: [id; 16],
            start,
            length,
            kept: true,
            ..Default::default()
        }
    }

    #[test]
    fn nested_runs_follow_first_occurrence_and_skip_visitors_in_membership() {
        let paths = [0, 1, 0, 2, 3];
        let mut tabs = [
            tab(0, 0, 2),
            tab(1, 4, 1),
            tab(2, 0, 1),
            tab(3, 2, 2),
            tab(4, 0, 2),
            tab(5, 0, 0),
        ];
        tabs[1].visiting = true;
        let mut runs = [Run::default(); 4];
        let mut members = [0; 7];
        assert_eq!(nests(&tabs, &paths, &mut runs, &mut members), Some(3));
        assert_eq!(members, [0, 2, 3, 4, 0, 4, 3]);
        assert_eq!(runs[1].start, 4);
        assert_eq!(runs[1].length, 2);
        let mut order = [0; 6];
        assert_eq!(gather(&tabs, &paths, &[], &mut order), Some(true));
        assert_eq!(order, [0, 4, 2, 3, 1, 5]);
        let sorted = order.map(|i| tabs[i]);
        assert_eq!(gather(&sorted, &paths, &[], &mut order), Some(false));
        assert_eq!(nests(&tabs, &paths, &mut runs, &mut members[..6]), None);
        assert_eq!(gather(&tabs, &[], &[], &mut order), None);
    }

    #[test]
    fn task_tail_is_stable_and_cannot_duplicate_kept_or_missing_tabs() {
        let mut row = [0u8, 1, 2, 3, 4, 5, 6].map(|i| TreeTab {
            id: [i; 16],
            kept: i == 2,
            pin: i == 0 || i == 5,
            shared: i == 5,
            ..Default::default()
        });
        let tasks = [4u8, 1, 4, 2, 9].map(|i| [i; 16]);
        let mut order = [0; 7];
        assert_eq!(gather(&row, &[], &tasks, &mut order), Some(true));
        assert_eq!(order, [5, 0, 2, 3, 6, 4, 1]);
        row[3].id = row[1].id;
        assert_eq!(gather(&row, &[], &tasks, &mut order), None);
    }

    #[test]
    fn memoized_order_distinguishes_paths_and_tasks() {
        let mut plan = FolderPlan::default();
        let mut row = [tab(0, 0, 1), tab(1, 1, 1), tab(2, 2, 1)];
        let mut out = [0; 3];
        for _ in 0..2 {
            out.fill(0);
            assert!(plan.apply(&row, &[0, 1, 0], &[], &mut out));
            assert_eq!(out, [0, 2, 1]);
        }
        assert!(!plan.apply(&row, &[0, 1, 2], &[], &mut out));
        row[0].kept = false;
        row[2].kept = false;
        assert!(plan.apply(&row, &[0, 1, 2], &[[0; 16], [2; 16]], &mut out));
        assert_eq!(out, [1, 0, 2]);
        assert!(plan.apply(&row, &[0, 1, 2], &[[2; 16], [0; 16]], &mut out));
        assert_eq!(out, [1, 2, 0]);
    }

    #[test]
    fn carried_hidden_and_asking_members_count_once_under_the_deepest_parent() {
        let mut branches = [
            Branch {
                depth: 1,
                count: 4,
                folding: true,
                ..Default::default()
            },
            Branch {
                depth: 2,
                count: 3,
                open: true,
                ..Default::default()
            },
        ];
        let paths = [0, 0, 1];
        let mut leaves = [1u8, 2, 3, 4, 1, 2, 3].map(|i| Leaf {
            id: [i; 16],
            awake: i == 2,
            focused: i == 3,
            suppressed: i == 3,
            ..Default::default()
        });
        leaves[0].asking = true;
        assert_eq!(layout(&mut branches, &paths, &mut leaves), Some(2));
        assert!(branches[0].head && !branches[1].head);
        assert_eq!(branches[1].visible, 1);
        assert!(!leaves[0].owner && leaves[4].owner && leaves[4].shown);
        assert_eq!(leaves[5].order, 1);
        assert!(leaves[6].listed && !leaves[6].shown);
        branches[1].carried = true;
        assert_eq!(layout(&mut branches, &paths, &mut leaves), Some(4));
        assert!(!leaves[4].shown);
        assert_eq!(layout(&mut branches, &paths[..1], &mut leaves), None);
    }
}
