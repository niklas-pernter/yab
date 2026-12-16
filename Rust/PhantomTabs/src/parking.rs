//! A space switch has two snapshots. Direction and drag visits are known before
//! the turn starts. Tab ownership is stable only after agents and pins settle.
use super::{read, write, Pair};
use std::collections::HashMap;

#[repr(C)]
pub struct SpaceTurn {
    forward: bool,
    visit: bool,
}

/// # Safety
/// Lend count readable page IDs in the window's current swipe order.
#[no_mangle]
pub unsafe extern "C" fn phantom_space_turn(
    pages: *const [u8; 16],
    count: usize,
    route: Pair,
    carrying: bool,
    returning: bool,
    mail: bool,
) -> SpaceTurn {
    let pages = unsafe { read(pages, count) };
    // A workspace hidden during a swipe has the original index-zero fallback.
    let index = |id| pages.iter().position(|page| page == id).unwrap_or(0);
    SpaceTurn {
        forward: index(&route.second) > index(&route.first),
        visit: carrying && !returning && !mail,
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ParkingTab {
    id: [u8; 16],
    traveling: bool,
    bench: bool,
    shared: bool,
    active: bool,
    has_home: bool,
    returning: bool,
    route: u8,
    home: u8,
}

#[repr(C)]
pub struct ParkingPair {
    pair: Pair,
    routes: u8,
}

#[repr(C)]
pub struct ParkingPlan {
    local: usize,
    remember: bool,
    park_shared: bool,
}

const LOCAL: u8 = 1;
const ASIDE: u8 = 2;
const JOIN: u8 = 4;
const TRAVEL: u8 = 8;

fn park(
    row: &mut [ParkingTab],
    splits: &mut [ParkingPair],
    from_shared: bool,
    to_shared: bool,
) -> ParkingPlan {
    let mut plan = ParkingPlan {
        local: 0,
        remember: false,
        park_shared: from_shared && !to_shared,
    };
    // Ordinary rows without splits need no allocation. With splits, index
    // eligible halves once instead of filtering the whole row for every pair.
    let mut membership = HashMap::new();
    for tab in row {
        let along = tab.traveling || (tab.shared && from_shared && to_shared);
        tab.route = match (along, tab.shared) {
            (false, false) => LOCAL,
            (false, true) => ASIDE,
            (true, true) if to_shared => JOIN,
            (true, _) => TRAVEL,
        };
        // Only borrowed user tabs acquire a home. A working shared pin can
        // accompany its agent without joining a separate sign-in's pins.
        tab.home = if !along || tab.bench || tab.shared {
            0
        } else if !tab.has_home {
            1
        } else if tab.returning {
            2
        } else {
            0
        };
        plan.local += usize::from(tab.route == LOCAL);
        plan.remember |= tab.active && (tab.route == LOCAL || (from_shared && tab.shared));
        plan.park_shared |= !to_shared && tab.route == ASIDE;
        if !splits.is_empty() && tab.route != TRAVEL {
            *membership.entry(tab.id).or_insert(0) |= tab.route;
        }
    }
    for split in splits {
        let routes = |id| membership.get(id).copied().unwrap_or(0);
        split.routes = routes(&split.pair.first) & routes(&split.pair.second);
    }
    plan
}

/// # Safety
/// Lend exclusive, disjoint row and split buffers of count and npairs elements.
#[no_mangle]
pub unsafe extern "C" fn phantom_park_space(
    row: *mut ParkingTab,
    count: usize,
    splits: *mut ParkingPair,
    npairs: usize,
    from_shared: bool,
    to_shared: bool,
) -> ParkingPlan {
    let row = unsafe { write(row, count) };
    let splits = unsafe { write(splits, npairs) };
    park(row, splits, from_shared, to_shared)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: u8) -> ParkingTab {
        ParkingTab {
            id: [id; 16],
            ..Default::default()
        }
    }

    fn split(first: u8, second: u8) -> ParkingPair {
        ParkingPair {
            pair: Pair {
                first: [first; 16],
                second: [second; 16],
            },
            routes: 0,
        }
    }

    #[test]
    fn only_drag_visits_hide_the_front_and_mail_never_does() {
        let pages = [[7; 16], [8; 16], [9; 16]];
        let turn = |a, b, carrying, home, mail| unsafe {
            phantom_space_turn(
                pages.as_ptr(),
                pages.len(),
                split(a, b).pair,
                carrying,
                home,
                mail,
            )
        };
        assert!(turn(7, 9, false, false, false).forward);
        assert!(!turn(9, 7, true, false, false).forward);
        assert!(!turn(7, 9, false, false, false).visit);
        assert!(turn(9, 7, true, false, false).visit);
        assert!(!turn(9, 7, true, true, false).visit);
        assert!(!turn(9, 7, true, false, true).visit);
        assert!(turn(3, 8, false, false, false).forward);
        assert!(!turn(8, 3, false, false, false).forward);
    }

    #[test]
    fn shared_pairs_cross_only_with_both_halves() {
        let mut row = [tab(1), tab(2), tab(3), tab(4), tab(5)];
        row[1].shared = true;
        row[1].active = true;
        row[2].shared = true;
        row[4].traveling = true;
        let mut splits = [
            split(2, 3),
            split(1, 4),
            split(1, 3),
            split(4, 5),
            split(5, 8),
        ];
        let plan = park(&mut row, &mut splits, true, true);
        assert_eq!(plan.local, 2);
        assert!(plan.remember && !plan.park_shared);
        assert_eq!(row.map(|t| t.route), [LOCAL, JOIN, JOIN, LOCAL, TRAVEL]);
        assert_eq!(splits.each_ref().map(|p| p.routes), [JOIN, LOCAL, 0, 0, 0]);
        let plan = park(&mut row, &mut splits, true, false);
        assert!(plan.remember && plan.park_shared);
        assert_eq!(splits.each_ref().map(|p| p.routes), [ASIDE, LOCAL, 0, 0, 0]);
        row[2].traveling = true;
        let plan = park(&mut row, &mut splits, false, false);
        assert!(!plan.remember && plan.park_shared);
        assert_eq!(row[2].route, TRAVEL);
        assert_eq!(splits[0].routes, 0);
    }

    #[test]
    fn guests_keep_their_original_home_until_they_return() {
        let mut row = [tab(1), tab(2), tab(3), tab(4), tab(5)];
        for t in &mut row {
            t.traveling = true;
        }
        row[0].active = true;
        row[1].has_home = true;
        row[2].has_home = true;
        row[2].returning = true;
        row[3].bench = true;
        row[4].shared = true;
        let plan = park(&mut row, &mut [], false, true);
        assert_eq!(plan.local, 0);
        assert!(!plan.remember);
        assert_eq!(row.map(|t| t.home), [1, 0, 2, 0, 0]);
        assert_eq!(row.map(|t| t.route), [TRAVEL, TRAVEL, TRAVEL, TRAVEL, JOIN]);
    }

    #[test]
    fn empty_rows_still_leave_a_place_for_pins_to_return_to() {
        let plan = unsafe {
            phantom_park_space(
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                0,
                true,
                false,
            )
        };
        assert_eq!(plan.local, 0);
        assert!(plan.park_shared && !plan.remember);
    }
}
