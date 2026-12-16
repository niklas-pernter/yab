//! Resolve a saved row into tab choices and a single final record per nest.
//! The host interns folder keys using Swift string equality, parses URLs,
//! and creates the actual tabs and folders after this pass.
use super::write;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RestoreTab {
    folder: usize,
    start: usize,
    count: usize,
    valid: bool,
    mail: bool,
    pin: bool,
    kept: bool,
    today: bool,
    ordinary: bool,
    search: bool,
    linked: bool,
    live: bool,
    include: bool,
    keyed: bool,
    shared: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RestoreFolder {
    source: usize,
    parent: usize,
    marks: usize,
    live: usize,
    step: bool,
    search: bool,
    linked: bool,
    ordinary: bool,
    fleeting: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RestoreOptions {
    keyed: usize,
    depth: usize,
    active: isize,
    selected: bool,
    fresh: bool,
    mail: bool,
    shared: bool,
}

#[repr(C)]
#[derive(Debug, PartialEq)]
pub struct RestoreSelection {
    active: isize,
    shared: isize,
    fresh: bool,
}

fn validate_path(path: &mut [usize], own: usize, depth: usize) {
    // The innermost suffix wins before duplicates are removed. At the
    // browser's depth of five this needs no allocation or hash table.
    let cut = path.len().saturating_sub(depth.saturating_sub(1));
    path[..cut].fill(0);
    for i in cut..path.len() {
        if path[i] == own || path[cut..i].contains(&path[i]) {
            path[i] = 0;
        }
    }
}

/// # Safety
/// Lend count writable path keys. A discarded key is replaced with zero.
#[no_mangle]
pub unsafe extern "C" fn phantom_restore_path(
    path: *mut usize,
    count: usize,
    own: usize,
    depth: usize,
) {
    validate_path(unsafe { write(path, count) }, own, depth)
}

fn file(
    tab: &RestoreTab,
    path: &mut [usize],
    folders: &mut [RestoreFolder],
    depth: usize,
) -> usize {
    let Some(path) = path
        .get_mut(tab.start..)
        .and_then(|tail| tail.get_mut(..tab.count))
    else {
        return 0;
    };
    validate_path(path, tab.folder, depth);
    let mut parent = 0;
    for (i, &key) in path.iter().enumerate() {
        if key == 0 || key > folders.len() {
            continue;
        }
        let above = &mut folders[key - 1];
        if above.source == 0 {
            above.source = tab.start + i + 1;
            above.step = true;
        }
        above.parent = parent;
        above.ordinary |= !tab.kept && tab.ordinary;
        parent = key;
    }
    parent
}

fn restore(
    tabs: &mut [RestoreTab],
    path: &mut [usize],
    folders: &mut [RestoreFolder],
    options: RestoreOptions,
) -> RestoreSelection {
    folders.fill(RestoreFolder::default());
    let shared_front = options.selected && options.active < 0;
    let mut result = RestoreSelection {
        active: -1,
        shared: if shared_front { !options.active } else { -1 },
        fresh: options.fresh && !shared_front,
    };
    for (i, tab) in tabs.iter_mut().enumerate() {
        tab.include = tab.valid && (!tab.mail || (options.mail && tab.pin));
        tab.keyed = tab.include && i < options.keyed;
        tab.shared = tab.include && options.shared;
        tab.kept &= tab.include && !tab.pin;
        let folder = tab.include && !tab.pin && (tab.kept || tab.today || tab.search);
        tab.pin |= tab.shared;
        if options.selected && !result.fresh && tab.include && options.active == i as isize {
            result.active = options.active;
        }
        if !folder || tab.folder == 0 || tab.folder > folders.len() {
            tab.folder = 0;
            continue;
        }
        let at = tab.folder - 1;
        if folders[at].source == 0 {
            folders[at].source = i + 1;
            folders[at].search = !tab.kept && !tab.today;
        }
        // A kept folder accepts the first path that gives it a parent.
        // A folder among today's tabs can move or return to the root.
        if (tab.kept && folders[at].parent == 0 && tab.count != 0) || (!tab.kept && tab.today) {
            let parent = file(tab, path, folders, options.depth);
            folders[at].parent = parent;
        }
        let nest = &mut folders[at];
        nest.marks = i + 1;
        if tab.kept {
            if tab.live && nest.live == 0 {
                nest.live = i + 1;
            }
            nest.linked |= tab.linked;
        } else if tab.today {
            nest.ordinary = tab.ordinary;
            nest.fleeting = !tab.ordinary;
            nest.linked = tab.linked;
        }
    }
    result
}

/// # Safety
/// Lend disjoint writable slices of count tabs, steps path keys and keys
/// folder records. Source positions always reference the original slices.
#[no_mangle]
pub unsafe extern "C" fn phantom_restore_rows(
    tabs: *mut RestoreTab,
    count: usize,
    path: *mut usize,
    steps: usize,
    folders: *mut RestoreFolder,
    keys: usize,
    options: RestoreOptions,
) -> RestoreSelection {
    restore(
        unsafe { write(tabs, count) },
        unsafe { write(path, steps) },
        unsafe { write(folders, keys) },
        options,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> RestoreOptions {
        RestoreOptions {
            depth: 5,
            selected: true,
            ..Default::default()
        }
    }

    fn kept(folder: usize, start: usize, count: usize) -> RestoreTab {
        RestoreTab {
            folder,
            start,
            count,
            valid: true,
            kept: true,
            ..Default::default()
        }
    }

    #[test]
    fn repeated_kept_folders_reuse_the_original_path_and_last_direct_mark() {
        let mut tabs = [kept(3, 0, 2), kept(3, 2, 1), kept(2, 0, 0)];
        tabs[0].linked = true;
        tabs[1].live = true;
        let mut folders = [RestoreFolder::default(); 4];
        let mut path = [1, 2, 4];
        let selected = restore(&mut tabs, &mut path, &mut folders, options());
        assert_eq!(selected.active, 0);
        let [root, parent, child, unused] = folders;
        assert!(root.step && parent.step && !child.step);
        assert_eq!((root.parent, parent.parent, child.parent), (0, 1, 2));
        assert_eq!((child.source, child.marks, child.live), (1, 2, 2));
        assert!(child.linked);
        assert_eq!(parent.marks, 3);
        assert_eq!(unused.source, 0);
    }

    #[test]
    fn today_propagates_ordinary_and_overrides_a_previous_path() {
        let first = RestoreTab {
            kept: false,
            today: true,
            ordinary: true,
            ..kept(2, 0, 1)
        };
        let next = RestoreTab {
            ordinary: false,
            start: 1,
            ..first
        };
        let mut folders = [RestoreFolder::default(); 3];
        restore(&mut [first, next], &mut [1, 3], &mut folders, options());
        assert!(folders[0].ordinary);
        assert!(!folders[1].ordinary && folders[1].fleeting);
        assert!(!folders[2].ordinary);
        assert_eq!(folders[1].parent, 3);
    }

    #[test]
    fn mail_requires_an_explicit_pin_even_on_the_shared_row() {
        let loose = RestoreTab {
            mail: true,
            ..kept(1, 0, 0)
        };
        let mut tabs = [
            loose,
            RestoreTab { pin: true, ..loose },
            RestoreTab {
                valid: false,
                ..loose
            },
        ];
        let opts = RestoreOptions {
            active: 0,
            mail: true,
            shared: true,
            keyed: 2,
            ..options()
        };
        let mut folders = [RestoreFolder::default()];
        let selected = restore(&mut tabs, &mut [], &mut folders, opts);
        assert_eq!(selected.active, -1);
        assert!(!tabs[0].include && !tabs[2].include);
        assert!(tabs[1].include && tabs[1].keyed && tabs[1].shared && !tabs[1].kept);
        assert_eq!(folders[0].source, 0);
        let mut tab = [RestoreTab { pin: true, ..loose }];
        restore(&mut tab, &mut [], &mut folders, options());
        assert!(!tab[0].include);
    }

    #[test]
    fn self_references_repeated_ancestors_and_damaged_ranges_are_safe() {
        let mut path = [9, 2, 1, 2, 3];
        validate_path(&mut path, 1, 5);
        assert_eq!(path, [0, 2, 0, 0, 3]);
        let mut tabs = [
            kept(1, usize::MAX, 3),
            kept(0, 0, 1),
            kept(9, 0, 4),
            kept(2, 1, 4),
        ];
        let mut folders = [RestoreFolder::default(); 2];
        restore(&mut tabs, &mut path, &mut folders, options());
        assert!(tabs.iter().all(|tab| tab.include));
        assert_eq!(tabs.map(|tab| tab.folder), [1, 0, 0, 2]);
        assert_eq!(folders[0].parent, 0);
        assert_eq!(folders[1].parent, 0);
    }

    #[test]
    fn negative_front_is_a_shared_pin_and_fresh_windows_do_not_wake_a_local_page() {
        let selected = |active, fresh: bool, selected| {
            restore(
                &mut [kept(0, 0, 0)],
                &mut [],
                &mut [],
                RestoreOptions {
                    active,
                    fresh,
                    selected,
                    ..options()
                },
            )
        };
        assert_eq!(
            selected(-3, true, true),
            RestoreSelection {
                active: -1,
                shared: 2,
                fresh: false
            }
        );
        assert_eq!(selected(isize::MIN, false, true).shared, isize::MAX);
        assert_eq!(selected(0, true, true).active, -1);
        assert_eq!(selected(0, false, false).active, -1);
        assert_eq!(selected(12, false, true).active, -1);
    }
}
