//! Model responses and late Tidy results use the same acceptance rules.
//! The host retains all titles, URLs, folder names and tab identities.
use super::{folders::Run, read, write};
use std::collections::HashSet;

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct TidyTab {
    pin: bool,
    kept: bool,
    eligible: bool,
}

struct Group {
    folder: usize,
    members: Vec<usize>,
}

// A rejected singleton cannot reserve a tab against a later group.
// Resolve before deduplication: distinct model numbers may now alias.
fn collect(
    runs: &[Run],
    numbers: &[isize],
    resolve: impl Fn(isize) -> Option<usize>,
) -> (Vec<Group>, HashSet<usize>) {
    let mut groups = Vec::new();
    let mut claimed = HashSet::new();
    for run in runs {
        let Some(end) = run.start.checked_add(run.length) else {
            continue;
        };
        let Some(list) = numbers.get(run.start..end) else {
            continue;
        };
        let mut members = Vec::new();
        for slot in list.iter().copied().filter_map(&resolve) {
            if claimed.insert(slot) {
                members.push(slot);
            }
        }
        match members.as_slice() {
            [] => {}
            [only] => {
                claimed.remove(only);
            }
            _ => groups.push(Group {
                folder: run.folder,
                members,
            }),
        }
    }
    (groups, claimed)
}

fn answer(runs: &mut [Run], numbers: &mut [isize], count: isize, origin: isize) -> usize {
    let (groups, _) = collect(runs, numbers, |number| {
        let index = number.checked_sub(origin)?;
        (0..count).contains(&index).then_some(index as usize)
    });
    let mut start = 0;
    for (run, group) in runs.iter_mut().zip(&groups) {
        *run = Run {
            folder: group.folder,
            start,
            length: group.members.len(),
        };
        for &index in &group.members {
            numbers[start] = index as isize;
            start += 1;
        }
    }
    groups.len()
}

/// # Safety
/// Lend disjoint writable buffers covering ngroups runs and nnumbers
/// signed tab numbers. The returned prefix references compacted numbers.
#[no_mangle]
pub unsafe extern "C" fn phantom_tidy_answer(
    runs: *mut Run,
    ngroups: usize,
    numbers: *mut isize,
    nnumbers: usize,
    count: isize,
    origin: isize,
) -> usize {
    unsafe {
        answer(
            write(runs, ngroups),
            write(numbers, nnumbers),
            count,
            origin,
        )
    }
}

fn plan(
    row: &[TidyTab],
    slots: &[isize],
    runs: &mut [Run],
    numbers: &[isize],
    order: &mut [usize],
) -> usize {
    // The window resolves identity a second time when the model returns.
    // Signed -1 means the original tab has moved away or been replaced.
    let (mut groups, claimed) = collect(runs, numbers, |number| {
        let at = *slots.get(number as usize)? as usize;
        let tab = row.get(at)?;
        (tab.eligible && !tab.pin && !tab.kept).then_some(at)
    });
    if groups.is_empty() {
        return 0;
    }
    // Only group members need sorting. Everything else stays in relative
    // order, including pairs and the tabs that arrived during the request.
    for group in &mut groups {
        group.members.sort_unstable();
    }
    groups.sort_unstable_by_key(|group| group.members[0]);
    let mut next = 0;
    let pins = row.iter().enumerate().filter(|(_, tab)| tab.pin);
    let kept = row
        .iter()
        .enumerate()
        .filter(|(_, tab)| !tab.pin && tab.kept);
    for (slot, _) in pins.chain(kept) {
        order[next] = slot;
        next += 1;
    }
    for (run, group) in runs.iter_mut().zip(&groups) {
        *run = Run {
            folder: group.folder,
            start: next,
            length: group.members.len(),
        };
        let end = next + run.length;
        order[next..end].copy_from_slice(&group.members);
        next = end;
    }
    for (slot, tab) in row.iter().enumerate() {
        if !tab.pin && !tab.kept && !claimed.contains(&slot) {
            order[next] = slot;
            next += 1;
        }
    }
    debug_assert_eq!(next, row.len());
    groups.len()
}

/// # Safety
/// Lend count row entries, nslots identity-checked positions, ngroups
/// exclusive runs, nnumbers signed indices and count exclusive order slots.
/// Zero leaves the row alone. Otherwise the runs index the complete order.
#[no_mangle]
pub unsafe extern "C" fn phantom_tidy_plan(
    row: *const TidyTab,
    count: usize,
    slots: *const isize,
    nslots: usize,
    runs: *mut Run,
    ngroups: usize,
    numbers: *const isize,
    nnumbers: usize,
    order: *mut usize,
) -> usize {
    unsafe {
        plan(
            read(row, count),
            read(slots, nslots),
            write(runs, ngroups),
            read(numbers, nnumbers),
            write(order, count),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(folder: usize, start: usize, length: usize) -> Run {
        Run {
            folder,
            start,
            length,
        }
    }

    #[test]
    fn rejected_singletons_leave_no_claim_and_numbers_keep_model_order() {
        let mut runs = [run(0, 0, 2), run(1, 2, 6), run(2, 8, 3)];
        let mut numbers = [2, 2, 2, isize::MIN, 1, 0, 2, 5, 2, 4, 3];
        let used = unsafe {
            phantom_tidy_answer(
                runs.as_mut_ptr(),
                runs.len(),
                numbers.as_mut_ptr(),
                numbers.len(),
                4,
                1,
            )
        };
        assert_eq!(used, 2);
        assert_eq!(&numbers[..4], &[1, 0, 3, 2]);
        assert_eq!(
            runs[..2]
                .iter()
                .map(|r| (r.folder, r.start, r.length))
                .collect::<Vec<_>>(),
            [(1, 0, 2), (2, 2, 2)]
        );
    }

    #[test]
    fn checked_origins_and_malformed_ranges_cannot_trap() {
        for origin in [isize::MIN, 0, 1] {
            let mut runs = [run(1, usize::MAX, 2), run(2, 0, 3)];
            let mut numbers = [origin, origin + 1, isize::MAX];
            assert_eq!(answer(&mut runs, &mut numbers, 2, origin), 1);
            assert_eq!(&numbers[..2], &[0, 1]);
            assert_eq!(runs[0].folder, 2);
        }
        for count in [isize::MIN, -1, 0, 1] {
            assert_eq!(answer(&mut [run(0, 0, 2)], &mut [0, 1], count, 0), 0);
        }
        assert_eq!(
            answer(
                &mut [run(0, 0, 2)],
                &mut [isize::MIN, isize::MAX],
                2,
                isize::MAX
            ),
            0
        );
    }

    #[test]
    fn late_answers_use_current_order_and_preserve_every_tab_once() {
        let mut row = [TidyTab {
            eligible: true,
            ..Default::default()
        }; 10];
        row[2].pin = true;
        row[2].kept = true;
        row[5].kept = true;
        row[6].eligible = false;
        row[7].eligible = false;
        let slots = [8, 4, 9, 1, -1, 8, 6, 7, 5, 2];
        let mut runs = [run(0, 0, 3), run(1, 3, 4), run(2, 7, 8)];
        let numbers = [0, 5, 4, 0, 1, 4, 5, 3, 2, 1, 6, 7, 8, 9, isize::MIN];
        let mut order = [0; 10];
        let used = unsafe {
            phantom_tidy_plan(
                row.as_ptr(),
                row.len(),
                slots.as_ptr(),
                slots.len(),
                runs.as_mut_ptr(),
                runs.len(),
                numbers.as_ptr(),
                numbers.len(),
                order.as_mut_ptr(),
            )
        };
        assert_eq!(used, 2);
        assert_eq!(order, [2, 5, 1, 9, 4, 8, 0, 3, 6, 7]);
        assert_eq!((runs[0].folder, runs[0].start, runs[0].length), (2, 2, 2));
        assert_eq!((runs[1].folder, runs[1].start, runs[1].length), (1, 4, 2));
    }

    #[test]
    fn vanished_or_ineligible_members_are_a_noop() {
        let mut order = [99, 99];
        let mut row = [TidyTab::default(); 2];
        row[0].eligible = true;
        let mut runs = [run(0, 0, 4)];
        assert_eq!(
            plan(&row, &[0, 1, -1], &mut runs, &[0, 1, 2, 99], &mut order),
            0
        );
        assert_eq!(order, [99, 99]);
    }
}
