//! Cleanup never asks a page to wake. The host queries live task and
//! platform state only for candidates that pass the cheap gates here.
use super::write;
use std::collections::HashSet;

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct CleanupTab {
    touched: f64,
    elsewhere: f64,
    active: bool,
    split: bool,
    peek: bool,
    retained: bool,
    bench: bool,
    blank: bool,
    unread: bool,
    terminal: bool,
    asleep: bool,
}

// Zero keeps a tab, one needs a task check and two also needs the live
// page check (drafts, sound, downloads, calls, floating video).
#[no_mangle]
pub extern "C" fn phantom_cleanup_probe(
    tab: CleanupTab,
    now: f64,
    wait: f64,
    automatic: bool,
    sleeps: bool,
) -> u8 {
    if tab.active
        || tab.split
        || tab.peek
        || tab.retained
        || tab.bench
        || tab.blank
        || tab.unread
        || tab.terminal
    {
        return 0;
    }
    if automatic {
        let age = now - tab.touched.max(tab.elsewhere);
        if age.is_nan() || wait.is_nan() || age < wait || (sleeps && !tab.asleep) {
            return 0;
        }
    }
    if tab.asleep {
        1
    } else {
        2
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Candidate {
    id: [u8; 16],
    folder: usize,
    eligible: bool,
}

fn finish(row: &mut [Candidate], automatic: bool, roots: &mut [usize]) {
    // Closing is keyed by ID. A replacement can briefly coexist with the
    // original, so protecting either copy must protect the other as well.
    let mut seen = HashSet::with_capacity(row.len());
    let mut repeated = HashSet::new();
    for tab in row.iter() {
        if !seen.insert(tab.id) {
            repeated.insert(tab.id);
        }
    }
    let mut retained = HashSet::new();
    for tab in row.iter_mut() {
        if repeated.contains(&tab.id) {
            tab.eligible = false;
        }
        if !tab.eligible && tab.folder != 0 {
            retained.insert(tab.folder);
        }
    }
    if automatic {
        // Automatic cleanup keeps Today's folders whole. Manual Clear
        // can remove individual tabs, but keeps nonempty folder roots.
        for tab in row {
            tab.eligible &= !retained.contains(&tab.folder);
        }
    }
    for root in roots {
        if retained.contains(root) {
            *root = 0;
        }
    }
}

/// # Safety
/// Borrow disjoint exclusive buffers of count entries and nroots slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_cleanup_finish(
    row: *mut Candidate,
    count: usize,
    automatic: bool,
    roots: *mut usize,
    nroots: usize,
) {
    unsafe { finish(write(row, count), automatic, write(roots, nroots)) }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct DustTab {
    id: [u8; 16],
    mate: [u8; 16],
    shared: bool,
    first: bool,
    action: u8,
}

/// # Safety
/// Borrow count exclusive rows. A split drawn as one row folds only
/// when both members leave. The second half has no row of its own.
#[no_mangle]
pub unsafe extern "C" fn phantom_cleanup_dust(row: *mut DustTab, count: usize) {
    let row = unsafe { write(row, count) };
    let ids: HashSet<_> = row
        .iter()
        .filter(|tab| tab.shared)
        .map(|tab| tab.id)
        .collect();
    for tab in row {
        tab.action = if !tab.shared {
            1
        } else if !ids.contains(&tab.mate) {
            0
        } else if tab.first {
            2
        } else {
            1
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(tab: CleanupTab, automatic: bool, sleeps: bool) -> u8 {
        phantom_cleanup_probe(tab, 100.0, 25.0, automatic, sleeps)
    }

    #[test]
    fn age_uses_the_most_recent_window_and_can_be_waived_by_clear() {
        let mut tab = CleanupTab {
            touched: 75.0,
            asleep: true,
            ..Default::default()
        };
        assert_eq!(probe(tab, true, true), 1);
        tab.elsewhere = 76.0;
        assert_eq!(probe(tab, true, true), 0);
        assert_eq!(probe(tab, false, true), 1);
        tab.elsewhere = 50.0;
        tab.asleep = false;
        assert_eq!(probe(tab, true, true), 0);
        assert_eq!(probe(tab, true, false), 2);
        assert_eq!(probe(tab, false, true), 2);
        tab.touched = 101.0;
        assert_eq!(probe(tab, true, false), 0);
    }

    #[test]
    fn protections_apply_to_both_clear_and_automatic_cleanup() {
        let base = CleanupTab::default();
        for mut tab in [
            CleanupTab {
                active: true,
                ..base
            },
            CleanupTab {
                split: true,
                ..base
            },
            CleanupTab { peek: true, ..base },
            CleanupTab {
                terminal: true,
                ..base
            },
            CleanupTab {
                blank: true,
                ..base
            },
            CleanupTab {
                retained: true,
                ..base
            },
            CleanupTab {
                bench: true,
                ..base
            },
            CleanupTab {
                unread: true,
                ..base
            },
        ] {
            for asleep in [false, true] {
                tab.asleep = asleep;
                assert_eq!(probe(tab, true, false), 0);
                assert_eq!(probe(tab, false, false), 0);
            }
        }
    }

    #[test]
    fn automatic_keeps_whole_folders_while_clear_preserves_only_surviving_roots() {
        let original = [
            (1, 0, true),
            (2, 1, true),
            (3, 1, false),
            (4, 2, true),
            (5, 2, true),
        ]
        .map(|(id, folder, eligible)| Candidate {
            id: [id; 16],
            folder,
            eligible,
        });
        let mut row = original;
        finish(&mut row, true, &mut []);
        assert_eq!(
            row.map(|tab| tab.eligible),
            [true, false, false, true, true]
        );
        let mut roots = [1, 1, 2, 3];
        row = original;
        finish(&mut row, false, &mut roots);
        assert_eq!(row.map(|tab| tab.eligible), [true, true, false, true, true]);
        assert_eq!(roots, [0, 0, 2, 3]);
    }

    #[test]
    fn stale_duplicate_id_cannot_close_a_replacement_or_its_folder() {
        let mut row = [(1, 0, false), (1, 1, true), (2, 1, true), (3, 0, true)].map(
            |(id, folder, eligible)| Candidate {
                id: [id; 16],
                folder,
                eligible,
            },
        );
        finish(&mut row, true, &mut []);
        assert_eq!(row.map(|tab| tab.eligible), [false, false, false, true]);
    }

    #[test]
    fn shared_rows_fold_only_when_both_halves_are_going() {
        let mut row = [
            (1, 2, true, true),
            (2, 1, true, false),
            (3, 4, true, true),
            (5, 6, true, false),
            (7, 8, false, true),
            (9, 9, false, false),
        ]
        .map(|(id, mate, shared, first)| DustTab {
            id: [id; 16],
            mate: [mate; 16],
            shared,
            first,
            action: 0,
        });
        unsafe { phantom_cleanup_dust(row.as_mut_ptr(), row.len()) };
        assert_eq!(row.map(|tab| tab.action), [2, 1, 0, 0, 1, 1]);
    }
}
