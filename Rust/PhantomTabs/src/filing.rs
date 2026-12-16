//! Stable row permutations for keeping, filing and moving folders.
//! The window retains all objects. Slots are valid only for this call.
use super::{read, write};

const KEEP: u8 = 0;
const RELEASE: u8 = 1;
const NEW_TODAY: u8 = 2;
const FILE_TODAY: u8 = 3;
const LAND_KEPT: u8 = 4;
const LAND_TODAY: u8 = 5;
const MOVE_KEPT: u8 = 6;
const MOVE_TODAY: u8 = 7;
const UNFILE_KEPT: u8 = 8;
const UNFILE_TODAY: u8 = 9;

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct FilingTab {
    pick: usize,
    mate: usize,
    pin: bool,
    kept: bool,
    keepable: bool,
    bench: bool,
    within: bool,
    under_root: bool,
    head: bool,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Request {
    kind: u8,
    indexed: bool,
    index: isize,
    anchor: isize,
}

#[repr(C)]
#[derive(Default, Debug, PartialEq)]
pub struct Plan {
    start: usize,
    count: usize,
}

#[repr(C)]
pub struct Anchor {
    first: usize,
    before: isize,
}

/// # Safety
/// Lend count readable slots. The first selected kept tab sets the new
/// folder position unless a specific kept anchor was given. Count only
/// kept tabs that remain outside the new folder before that position.
#[no_mangle]
pub unsafe extern "C" fn phantom_filing_anchor(
    row: *const FilingTab,
    count: usize,
    around: isize,
) -> Anchor {
    let row = unsafe { read(row, count) };
    let mut first = count;
    let mut before = -1;
    let mut outside = 0;
    for (i, tab) in row.iter().enumerate() {
        if tab.pick != 0 {
            first = first.min(i);
        }
        if !tab.kept {
            continue;
        }
        if i == around as usize || (before < 0 && tab.pick != 0) {
            before = outside;
        }
        if tab.pick == 0 {
            outside += 1;
        }
    }
    Anchor { first, before }
}

fn eligible(tab: &FilingTab, kind: u8) -> bool {
    !tab.pin
        && match kind {
            KEEP | NEW_TODAY => tab.keepable,
            RELEASE | UNFILE_KEPT => tab.kept,
            FILE_TODAY => !tab.bench,
            LAND_KEPT | LAND_TODAY | UNFILE_TODAY => true,
            MOVE_KEPT => tab.kept && tab.within,
            MOVE_TODAY => tab.within,
            _ => false,
        }
}

fn plan(row: &[FilingTab], request: Request, order: &mut [usize]) -> Plan {
    let kind = request.kind;
    let mut selected = vec![false; row.len()];
    for (slot, tab) in row.iter().enumerate() {
        if tab.pick == 0 && !matches!(kind, MOVE_KEPT | MOVE_TODAY) {
            continue;
        }
        let accepted = eligible(tab, kind);
        if accepted {
            selected[slot] = true;
        }
        if (kind == NEW_TODAY || (accepted && matches!(kind, KEEP | RELEASE)))
            && row.get(tab.mate).is_some_and(|mate| eligible(mate, kind))
        {
            selected[tab.mate] = true;
        }
    }
    let mut moving: Vec<_> = (0..row.len()).filter(|&i| selected[i]).collect();
    if moving.is_empty() || (kind == NEW_TODAY && moving.len() < 2) {
        return Plan::default();
    }
    // File into Today follows the caller's order. Other actions follow
    // the visible row even if the selection came from an unordered set.
    if kind == FILE_TODAY {
        moving.sort_unstable_by_key(|&i| row[i].pick);
    }
    let kept_only = matches!(kind, KEEP | RELEASE | MOVE_KEPT | UNFILE_KEPT);
    let mut base = 0;
    if kind != MOVE_TODAY {
        for (i, _) in row.iter().enumerate().filter(|(_, t)| t.pin) {
            order[base] = i;
            base += 1;
        }
    }
    let mut n = base;
    let mut end = None;
    let mut stand = None;
    let mut occupied = false;
    let mut kept = 0;
    for (i, tab) in row.iter().enumerate() {
        if selected[i] || (kind != MOVE_TODAY && tab.pin) || (kept_only && !tab.kept) {
            continue;
        }
        order[n] = i;
        n += 1;
        if tab.within {
            end = Some(n);
        }
        if tab.kept {
            if tab.head {
                stand = Some(base + kept);
            }
            occupied |= tab.under_root;
            kept += 1;
        }
    }
    let empty = if occupied { None } else { stand };
    let at = match kind {
        KEEP | MOVE_KEPT if request.indexed => base + (request.index.max(0) as usize).min(n - base),
        KEEP | LAND_KEPT => end.or(empty).unwrap_or(base + kept),
        RELEASE | MOVE_KEPT => n,
        NEW_TODAY => {
            let first = usize::try_from(request.anchor).unwrap_or(moving[0]);
            base + order[base..n].partition_point(|&slot| slot < first)
        }
        MOVE_TODAY => order[..n]
            .iter()
            .position(|&slot| slot == request.anchor as usize)
            .unwrap_or(n),
        UNFILE_KEPT if end.is_none() => {
            // The final member leaves a kept folder in place.
            for (i, slot) in order.iter_mut().enumerate() {
                *slot = i;
            }
            return Plan {
                start: moving[0],
                count: 1,
            };
        }
        _ => end.unwrap_or(n),
    };
    order.copy_within(at..n, at + moving.len());
    order[at..at + moving.len()].copy_from_slice(&moving);
    n += moving.len();
    if kept_only {
        for (i, tab) in row.iter().enumerate() {
            if !selected[i] && !tab.pin && !tab.kept {
                order[n] = i;
                n += 1;
            }
        }
    }
    debug_assert_eq!(n, row.len());
    Plan {
        start: at,
        count: moving.len(),
    }
}

/// # Safety
/// Lend count readable tabs and count exclusive writable order slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_file_tabs(
    row: *const FilingTab,
    count: usize,
    request: Request,
    order: *mut usize,
) -> Plan {
    unsafe { plan(read(row, count), request, write(order, count)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> [FilingTab; 8] {
        let mut row = [FilingTab {
            mate: 8,
            keepable: true,
            ..Default::default()
        }; 8];
        row[0].pin = true;
        for tab in &mut row[1..4] {
            tab.kept = true;
        }
        row[5].mate = 6;
        row[6].mate = 5;
        row
    }

    fn run(row: &[FilingTab], kind: u8, index: Option<isize>, anchor: isize) -> (Plan, Vec<usize>) {
        let mut order = vec![usize::MAX; row.len()];
        let request = Request {
            kind,
            indexed: index.is_some(),
            index: index.unwrap_or(0),
            anchor,
        };
        let result =
            unsafe { phantom_file_tabs(row.as_ptr(), row.len(), request, order.as_mut_ptr()) };
        if result.count != 0 {
            let mut sorted = order.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, (0..row.len()).collect::<Vec<_>>());
            assert!(result.start + result.count <= row.len());
        }
        (result, order)
    }

    #[test]
    fn keep_and_release_expand_a_split_in_row_order() {
        let mut row = sample();
        row[0].pick = 1;
        row[6].pick = 2;
        row[7].pick = 3;
        row[7].keepable = false;
        let (range, order) = run(&row, KEEP, Some(1), -1);
        assert_eq!(range, Plan { start: 2, count: 2 });
        assert_eq!(order, [0, 1, 5, 6, 2, 3, 4, 7]);
        row[5].kept = true;
        row[6].kept = true;
        let (range, order) = run(&row, RELEASE, None, -1);
        assert_eq!(range, Plan { start: 4, count: 2 });
        assert_eq!(order, [0, 1, 2, 3, 5, 6, 4, 7]);
    }

    #[test]
    fn populated_folder_then_empty_stand_then_kept_boundary() {
        let mut row = sample();
        row[7].pick = 1;
        row[2].head = true;
        for kind in [KEEP, LAND_KEPT] {
            assert_eq!(run(&row, kind, None, -1).0.start, 2);
            row[1].under_root = true;
            assert_eq!(run(&row, kind, None, -1).0.start, 4);
            row[2].within = true;
            assert_eq!(run(&row, kind, None, -1).0.start, 3);
            row[2].within = false;
            row[1].under_root = false;
        }
        assert_eq!(run(&row, KEEP, Some(isize::MIN), -1).0.start, 1);
        assert_eq!(run(&row, KEEP, Some(isize::MAX), -1).0.start, 4);
    }

    #[test]
    fn forming_and_filing_today_use_their_distinct_orders() {
        let mut row = sample();
        row[7].pick = 1;
        row[4].pick = 2;
        row[5].within = true;
        assert_eq!(run(&row, FILE_TODAY, None, -1).1, [0, 1, 2, 3, 5, 7, 4, 6]);
        assert_eq!(run(&row, NEW_TODAY, None, 7).1, [0, 1, 2, 3, 5, 6, 4, 7]);
        row[4].pick = 0;
        assert_eq!(run(&row, NEW_TODAY, None, -1).0.count, 0);
        assert_eq!(run(&row, LAND_TODAY, None, -1).0.start, 6);
        assert_eq!(run(&row, UNFILE_TODAY, None, -1).0.start, 6);
    }

    #[test]
    fn folder_drag_and_unfile_preserve_all_other_slots() {
        let mut row = sample();
        row[1].within = true;
        row[2].within = true;
        assert_eq!(
            run(&row, MOVE_KEPT, Some(12), -1).1,
            [0, 3, 1, 2, 4, 5, 6, 7]
        );
        assert_eq!(run(&row, MOVE_TODAY, None, 5).1, [0, 3, 4, 1, 2, 5, 6, 7]);
        row[1].pick = 1;
        assert_eq!(run(&row, UNFILE_KEPT, None, -1).1, [0, 2, 1, 3, 4, 5, 6, 7]);
        row[2].within = false;
        assert_eq!(run(&row, UNFILE_KEPT, None, -1).1, [0, 1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn anchor_counts_only_other_kept_tabs_before_the_drop() {
        let mut row = sample();
        row[1].pick = 2;
        row[3].pick = 1;
        let at = |around| unsafe { phantom_filing_anchor(row.as_ptr(), row.len(), around) };
        assert_eq!(at(-1).first, 1);
        assert_eq!(at(-1).before, 0);
        assert_eq!(at(3).before, 1);
        assert_eq!(at(7).before, 0);
    }
}
