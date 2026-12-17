//! Terminal policy. The host owns the PTY, shell and displayed strings.
mod pulls;
mod signal;
mod watch;
use super::read;

#[repr(C)]
#[derive(Debug, PartialEq)]
pub struct Foreground {
    group: i32,
    command: bool,
    directory: bool,
}

/// A prompt can change directory. While a child owns the terminal, only
/// the transition needs a fresh directory and command lookup.
#[no_mangle]
pub extern "C" fn phantom_foreground(previous: i32, shell: i32, group: i32) -> Foreground {
    let group = if group > 0 && group != shell {
        group
    } else {
        0
    };
    Foreground {
        group,
        command: previous != group,
        directory: group == 0 || group != previous,
    }
}

// The monitor and workspace marks share the same priority. The first
// event wins a tie, so a later equivalent record can't steal its title.
fn lead(states: &[u8]) -> usize {
    let mut best = states.len();
    let mut rank = 5;
    for (i, state) in states.iter().enumerate() {
        let priority = status_priority(*state);
        if priority < rank {
            rank = priority;
            best = i;
            if rank == 0 {
                break;
            }
        }
    }
    best
}

pub(super) fn status_priority(state: u8) -> u8 {
    match state {
        1 => 0, // blocked
        2 => 2, // working
        3 => 3, // done
        4 => 1, // failed
        5 => 4, // idle
        _ => 5,
    }
}

/// # Safety
/// Pass count readable states. Returns count if none has a status.
#[no_mangle]
pub unsafe extern "C" fn phantom_lead(states: *const u8, count: usize) -> usize {
    lead(unsafe { read(states, count) })
}

/// # Safety
/// Borrow count status bytes, with 255 separating successive workspaces.
/// Rank each workspace exactly as its mark does. Two blocked jobs in one
/// workspace contribute just one request to the Terminal badge.
#[no_mangle]
pub unsafe extern "C" fn phantom_workspace_asks(states: *const u8, count: usize) -> usize {
    unsafe { read(states, count) }
        .split(|&s| s == u8::MAX)
        .filter(|row| row.get(lead(row)) == Some(&1))
        .count()
}

#[test]
fn workspace_badge_counts_asking_workspaces_once() {
    let states = [255, 1, 1, 4, 255, 255, 2, 3, 4, 255, 4, 1];
    assert_eq!(
        unsafe { phantom_workspace_asks(states.as_ptr(), states.len()) },
        2
    );
    assert_eq!(unsafe { phantom_workspace_asks(std::ptr::null(), 0) }, 0);
}

#[repr(C)]
pub struct Indicator {
    pub(super) unseen: bool,
    pub(super) state: u8,
}

// Unseen completion persists until the user visits the tab. A repeated
// event (a progress title change, for example) must not re-arm the badge.
#[no_mangle]
pub extern "C" fn phantom_indicator(
    previous: u8,
    current: u8,
    active: bool,
    running: bool,
    unseen: bool,
) -> Indicator {
    let finished = matches!(current, 3 | 4);
    let unseen = !active && (unseen || (previous != current && finished));
    let state = match current {
        1 | 2 if running => current,
        3 | 4 if unseen => current,
        _ => 0,
    };
    Indicator { unseen, state }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Space {
    first: bool,
    terminal: bool,
    workspace: bool,
    current: bool,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Navigation {
    enabled: bool,
    terminal: bool,
    mail: bool,
    pages: bool,
    skip: bool,
    mail_at: usize,
}

// Workspaces follow Terminal in the column even when an import or a
// reorder put a regular space between two of them in the saved list.
fn workspace_slots(spaces: &[Space]) -> impl DoubleEndedIterator<Item = usize> + '_ {
    spaces
        .iter()
        .enumerate()
        .filter_map(|(i, space)| (space.workspace && !space.terminal).then_some(i))
}

fn neighbor(spaces: &[Space], closing: usize) -> Option<usize> {
    let space = spaces.get(closing)?;
    if space.terminal {
        return None;
    }
    if space.workspace {
        return workspace_slots(&spaces[..closing])
            .next_back()
            .or_else(|| spaces.iter().position(|space| space.terminal));
    }
    // Regular spaces keep their tray rule, above or below the first.
    (spaces.len() > 1).then(|| closing.checked_sub(1).unwrap_or(1))
}

/// # Safety
/// Lend count readable spaces. Returns count if there is no destination.
#[no_mangle]
pub unsafe extern "C" fn phantom_space_neighbor(
    spaces: *const Space,
    count: usize,
    closing: usize,
) -> usize {
    neighbor(unsafe { read(spaces, count) }, closing).unwrap_or(count)
}

/// # Safety
/// Lend count readable spaces. Convert a drop between workspace marks
/// to the corresponding saved slot, or count for an invalid move.
#[no_mangle]
pub unsafe extern "C" fn phantom_workspace_drop(
    spaces: *const Space,
    count: usize,
    target: usize,
) -> usize {
    let spaces = unsafe { read(spaces, count) };
    let mut found = false;
    let mut destination = count;
    for (position, slot) in workspace_slots(spaces).enumerate() {
        found |= spaces[slot].current;
        if position == target {
            destination = slot;
        }
    }
    if found {
        destination
    } else {
        count
    }
}

// Slots refer to saved spaces. One extra slot, spaces.len(), is the
// synthetic Mail space. A header swipe substitutes the current workspace
// for the Terminal page instead of visiting every workspace on the way.
fn navigate(spaces: &[Space], nav: Navigation, order: &mut [usize]) -> usize {
    let mut terminal = None;
    let mut current = None;
    let mut home = None;
    let mut n = 0;
    for (i, space) in spaces.iter().enumerate() {
        if space.current {
            current = Some(i);
        }
        if space.terminal {
            if nav.terminal {
                terminal.get_or_insert(i);
            }
        } else if !space.workspace {
            order[n] = i;
            if space.first {
                home.get_or_insert(i);
            }
            n += 1;
        }
    }
    if !nav.mail && terminal.is_none() {
        return n;
    }
    if !nav.enabled && n > 0 {
        order[0] = home.unwrap_or(order[0]);
        n = 1;
    }
    if nav.mail {
        let at = nav.mail_at.min(n);
        order.copy_within(at..n, at + 1);
        order[at] = spaces.len();
        n += 1;
    }
    if let Some(t) = terminal {
        let page = current
            .filter(|&i| nav.pages && nav.skip && (spaces[i].terminal || spaces[i].workspace));
        order[n] = page.unwrap_or(t);
        n += 1;
        if nav.pages && page.is_none() {
            for i in workspace_slots(spaces) {
                order[n] = i;
                n += 1;
            }
        }
    }
    n
}

/// # Safety
/// Lend count readable spaces and an exclusive output of count + 1 slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_spaces(
    spaces: *const Space,
    count: usize,
    nav: Navigation,
    order: *mut usize,
) -> usize {
    unsafe { navigate(read(spaces, count), nav, super::write(order, count + 1)) }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Transfer {
    id: [u8; 16],
    terminal: bool,
    shy: bool,
    traveling: bool,
    active: bool,
    moving: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TransferPair {
    pair: super::Pair,
    keep: bool,
    transfer: bool,
}

fn transfer(row: &mut [Transfer], splits: &mut [TransferPair], parked: bool) -> bool {
    let mut ids = std::collections::HashSet::new();
    let mut focus = false;
    for tab in row {
        tab.moving = tab.terminal && !tab.shy && !tab.traveling;
        if tab.moving {
            ids.insert(tab.id);
            focus |= tab.active;
        }
    }
    for split in splits {
        let left = ids.contains(&split.pair.first);
        let right = ids.contains(&split.pair.second);
        split.keep = !left && !right;
        split.transfer = parked && left && right;
    }
    focus
}

/// # Safety
/// Lend count exclusive candidate tabs and npairs disjoint, exclusive pairs.
#[no_mangle]
pub unsafe extern "C" fn phantom_transfer(
    row: *mut Transfer,
    count: usize,
    splits: *mut TransferPair,
    npairs: usize,
    parked: bool,
) -> bool {
    unsafe {
        transfer(
            super::write(row, count),
            super::write(splits, npairs),
            parked,
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switching_jobs_and_returning_to_prompt() {
        assert_eq!(
            phantom_foreground(0, 23, 23),
            Foreground {
                group: 0,
                command: false,
                directory: true
            }
        );
        assert_eq!(
            phantom_foreground(0, 23, 42),
            Foreground {
                group: 42,
                command: true,
                directory: true
            }
        );
        assert_eq!(
            phantom_foreground(42, 23, 42),
            Foreground {
                group: 42,
                command: false,
                directory: false
            }
        );
        assert_eq!(
            phantom_foreground(42, 23, 43),
            Foreground {
                group: 43,
                command: true,
                directory: true
            }
        );
        assert_eq!(
            phantom_foreground(43, 23, -1),
            Foreground {
                group: 0,
                command: true,
                directory: true
            }
        );
    }

    #[test]
    fn attention_and_failure_take_priority_over_activity() {
        assert_eq!(lead(&[]), 0);
        assert_eq!(lead(&[0, 0]), 2);
        assert_eq!(lead(&[5, 3, 2, 4, 1, 1]), 4);
        assert_eq!(lead(&[2, 4, 4, 3]), 1);
        assert_eq!(lead(&[0, 3, 2]), 2);
    }

    #[test]
    fn completion_is_acknowledged_only_once() {
        let first = phantom_indicator(2, 3, false, false, false);
        assert!(first.unseen);
        assert_eq!(first.state, 3);
        assert!(!phantom_indicator(3, 3, true, false, true).unseen);
        assert!(!phantom_indicator(3, 3, false, false, false).unseen);
        assert_eq!(phantom_indicator(3, 4, false, false, false).state, 4);
        assert_eq!(phantom_indicator(2, 1, false, false, false).state, 0);
        assert_eq!(phantom_indicator(2, 1, true, true, false).state, 1);
        assert_eq!(phantom_indicator(3, 4, true, false, false).state, 0);
    }

    #[test]
    fn terminal_and_workspace_pages_with_and_without_user_spaces() {
        let mut spaces = [Space::default(); 5];
        spaces[1].terminal = true;
        spaces[2].workspace = true;
        spaces[2].current = true;
        spaces[3].first = true;
        spaces[4].workspace = true;
        let mut nav = Navigation {
            enabled: true,
            terminal: true,
            mail: true,
            mail_at: 1,
            ..Default::default()
        };
        let order = |nav| {
            let mut out = [0; 6];
            let n = navigate(&spaces, nav, &mut out);
            out[..n].to_vec()
        };
        assert_eq!(order(nav), [0, 5, 3, 1]);
        nav.pages = true;
        assert_eq!(order(nav), [0, 5, 3, 1, 2, 4]);
        nav.skip = true;
        assert_eq!(order(nav), [0, 5, 3, 2]);
        nav.enabled = false;
        assert_eq!(order(nav), [3, 5, 2]);
        nav.terminal = false;
        assert_eq!(order(nav), [3, 5]);
        nav.mail = false;
        assert_eq!(order(nav), [0, 3]);
        assert_eq!(navigate(&[], nav, &mut [0]), 0);
    }

    #[test]
    fn closing_and_reordering_follow_the_visible_workspace_marks() {
        let mut spaces = [Space::default(); 6];
        spaces[1].workspace = true;
        spaces[2].terminal = true;
        spaces[3].workspace = true;
        spaces[5].workspace = true;
        spaces[5].current = true;
        let len = spaces.len();
        let neighbor = |at| unsafe { phantom_space_neighbor(spaces.as_ptr(), len, at) };
        assert_eq!(neighbor(5), 3);
        assert_eq!(neighbor(3), 1);
        assert_eq!(neighbor(1), 2);
        assert_eq!(neighbor(2), len);
        assert_eq!(neighbor(len), len);
        let drop = |target| unsafe { phantom_workspace_drop(spaces.as_ptr(), len, target) };
        assert_eq!([drop(0), drop(1), drop(2), drop(3)], [1, 3, 5, len]);
        spaces[5].current = false;
        spaces[0].current = true;
        assert_eq!(
            unsafe { phantom_workspace_drop(spaces.as_ptr(), len, 1) },
            len
        );
    }

    #[test]
    fn closing_regular_spaces_respects_the_tray() {
        let spaces = [Space::default(); 3];
        assert_eq!(neighbor(&spaces, 0), Some(1));
        assert_eq!(neighbor(&spaces, 1), Some(0));
        assert_eq!(neighbor(&spaces, 2), Some(1));
        assert_eq!(neighbor(&spaces[..1], 0), None);
        assert_eq!(neighbor(&[], 0), None);
    }

    #[test]
    fn transfers_keep_only_complete_parked_splits_and_exclude_private_and_traveling_tabs() {
        let mut row = [1u8, 2, 3, 4, 5, 6].map(|id| Transfer {
            id: [id; 16],
            terminal: id != 6,
            active: id == 1,
            shy: id == 4,
            traveling: id == 5,
            moving: false,
        });
        let mut splits = [(1, 2), (3, 4), (5, 6)].map(|(a, b)| TransferPair {
            pair: super::super::Pair {
                first: [a; 16],
                second: [b; 16],
            },
            keep: false,
            transfer: false,
        });
        assert!(transfer(&mut row, &mut splits, true));
        assert_eq!(
            row.map(|t| t.moving),
            [true, true, true, false, false, false]
        );
        assert_eq!(
            splits.map(|p| (p.keep, p.transfer)),
            [(false, true), (false, false), (true, false)]
        );
        row[0].active = false;
        assert!(!transfer(&mut row, &mut splits, false));
        assert!(!splits.iter().any(|p| p.transfer));
    }
}

/// Title and status changes must see foreground transitions immediately.
/// A timer tick just after one of those events can reuse that sample.
#[no_mangle]
pub extern "C" fn phantom_poll(last: f64, now: f64, periodic: bool) -> bool {
    !periodic || !(0.0..0.25).contains(&(now - last))
}

#[test]
fn events_preempt_polling() {
    assert!(phantom_poll(1.0, 1.0, false));
    assert!(!phantom_poll(1.0, 1.1, true));
    assert!(phantom_poll(1.0, 2.0, true));
    assert!(phantom_poll(2.0, 1.0, true));
}
