//! Visible activity across browser tasks and terminal agents. Only ephemeral
//! keys and status bits cross this boundary. No titles, prompts or URLs.
use super::{read, write};
use std::collections::{HashMap, HashSet};

const ASKS: u8 = 0;
const WORKING: u8 = 1;
const EARLIER: u8 = 2;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Item {
    owner: u64,
    site: usize,
    touched: f64,
    idle: f64,
    terminal: u8,
    tab: bool,
    handoff: bool,
    live: bool,
    attached: bool,
    matched: bool,
    shell: bool,
}

impl Item {
    fn asking(self) -> bool {
        if self.owner == 0 {
            self.terminal == 1
        } else {
            self.tab && self.handoff
        }
    }

    fn working(self, rest: f64) -> bool {
        if self.owner == 0 {
            self.terminal == 2
        } else {
            self.live && !(self.attached && self.idle >= rest)
        }
    }

    fn date(self) -> f64 {
        if self.touched.is_finite() {
            self.touched
        } else {
            f64::NEG_INFINITY
        }
    }
}

#[repr(C)]
#[derive(Debug, PartialEq, Eq)]
pub struct Summary {
    first: usize,
    total: usize,
    asking: bool,
}

// Requests count individual tabs. Work counts distinct browser sessions
// plus one for each working terminal, even if several share a command.
fn summary(items: &[Item], rest: f64) -> Summary {
    let mut result = Summary {
        first: items.len(),
        total: 0,
        asking: false,
    };
    let mut busy = HashSet::new();
    for (slot, item) in items.iter().enumerate() {
        if item.asking() {
            if !result.asking {
                result = Summary {
                    first: slot,
                    total: 0,
                    asking: true,
                };
            }
            result.total += 1;
        } else if !result.asking
            && item.working(rest)
            && (item.owner == 0 || busy.insert(item.owner))
        {
            if result.total == 0 {
                result.first = slot;
            }
            result.total += 1;
        }
    }
    result
}

/// # Safety
/// Supply count initialized input records.
#[no_mangle]
pub unsafe extern "C" fn phantom_activity_summary(
    input: *const Item,
    count: usize,
    rest: f64,
) -> Summary {
    summary(unsafe { read(input, count) }, rest)
}

struct Worker {
    lead: usize,
    busy: bool,
    tabs: Vec<usize>,
}

// One record per held tab, then one per live routine (which may also
// have tabs). A filtered-out tab still makes a run nonempty.
fn workers(items: &[Item], rest: f64) -> Vec<Worker> {
    let mut by_owner = HashMap::new();
    let mut rows = Vec::new();
    for (slot, item) in items.iter().enumerate() {
        if item.owner == 0 || (!item.tab && !item.live) {
            continue;
        }
        let at = *by_owner.entry(item.owner).or_insert_with(|| {
            rows.push(Worker {
                lead: slot,
                busy: item.working(rest),
                tabs: Vec::new(),
            });
            rows.len() - 1
        });
        if item.tab {
            rows[at].tabs.push(slot);
        }
    }
    rows.sort_by_key(|worker| !worker.busy);
    rows
}

#[repr(C)]
#[derive(Default, Clone, Copy, Debug)]
pub struct Group {
    lead: usize,
    start: usize,
    count: usize,
    part: u8,
}

/// # Safety
/// The input and both writable buffers must be disjoint and count elements long.
#[no_mangle]
pub unsafe extern "C" fn phantom_activity_workers(
    input: *const Item,
    count: usize,
    rest: f64,
    groups: *mut Group,
    members: *mut usize,
) -> usize {
    let rows = workers(unsafe { read(input, count) }, rest);
    let groups = unsafe { write(groups, count) };
    let members = unsafe { write(members, count) };
    let mut start = 0;
    for (group, row) in groups.iter_mut().zip(&rows) {
        *group = Group {
            lead: row.lead,
            start,
            count: row.tabs.len(),
            part: if row.busy { WORKING } else { EARLIER },
        };
        members[start..start + row.tabs.len()].copy_from_slice(&row.tabs);
        start += row.tabs.len();
    }
    rows.len()
}

fn lines(items: &[Item], rest: f64, groups: &mut [Group], members: &mut [usize]) -> usize {
    let mut sites = HashMap::<usize, usize>::new();
    let mut assignments = Vec::new();
    let mut count = 0;
    for worker in workers(items, rest) {
        if worker.tabs.is_empty() && worker.busy && items[worker.lead].matched {
            groups[count] = Group {
                lead: worker.lead,
                part: WORKING,
                ..Group::default()
            };
            count += 1;
        }
        for slot in worker.tabs {
            let item = items[slot];
            if !item.matched {
                continue;
            }
            let part = if item.asking() {
                ASKS
            } else if worker.busy {
                WORKING
            } else {
                EARLIER
            };
            // Handoffs, active tabs and protected shells always stand alone.
            let index = if part == EARLIER && item.site != 0 && !item.shell {
                *sites.entry(item.site).or_insert(count)
            } else {
                count
            };
            if index == count {
                groups[index] = Group {
                    lead: slot,
                    part,
                    ..Group::default()
                };
                count += 1;
            } else if item.date() > items[groups[index].lead].date() {
                groups[index].lead = slot;
            }
            if !item.shell {
                assignments.push((index, slot));
                groups[index].count += 1;
            }
        }
    }
    for (slot, item) in items.iter().enumerate() {
        if item.owner != 0 || !item.tab || !item.matched {
            continue;
        }
        let part = match item.terminal {
            1 => ASKS,
            2 => WORKING,
            3..=5 => EARLIER,
            _ => continue,
        };
        // A terminal is a destination only. It never becomes a Close target.
        groups[count] = Group {
            lead: slot,
            part,
            ..Group::default()
        };
        count += 1;
    }

    // Count first, then fill each site's slice once in encounter order.
    // A site with many tabs no longer copies its growing list on every hit.
    let groups = &mut groups[..count];
    let mut start = 0;
    for group in &mut *groups {
        group.start = start;
        start += group.count;
        group.count = 0;
    }
    for (index, slot) in assignments {
        let group = &mut groups[index];
        members[group.start + group.count] = slot;
        group.count += 1;
    }
    groups.sort_by(|a, b| {
        a.part.cmp(&b.part).then_with(|| {
            if a.part == EARLIER {
                items[b.lead]
                    .date()
                    .partial_cmp(&items[a.lead].date())
                    .unwrap_or(std::cmp::Ordering::Equal)
            } else {
                std::cmp::Ordering::Equal
            }
        })
    });
    count
}

/// # Safety
/// The input and both writable buffers must be disjoint and count elements long.
#[no_mangle]
pub unsafe extern "C" fn phantom_activity_lines(
    input: *const Item,
    count: usize,
    rest: f64,
    groups: *mut Group,
    members: *mut usize,
) -> usize {
    lines(
        unsafe { read(input, count) },
        rest,
        unsafe { write(groups, count) },
        unsafe { write(members, count) },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const REST: f64 = 90.;

    fn page(owner: u64, site: usize, touched: f64) -> Item {
        Item {
            owner,
            site,
            touched,
            tab: true,
            matched: true,
            ..Item::default()
        }
    }

    fn terminal(state: u8, touched: f64) -> Item {
        Item {
            terminal: state,
            shell: true,
            ..page(0, 1, touched)
        }
    }

    fn panel(items: &[Item]) -> Vec<(u8, usize, Vec<usize>)> {
        let mut groups = vec![Group::default(); items.len()];
        let mut slots = vec![usize::MAX; items.len()];
        let count = lines(items, REST, &mut groups, &mut slots);
        groups[..count]
            .iter()
            .map(|group| {
                (
                    group.part,
                    group.lead,
                    slots[group.start..group.start + group.count].to_vec(),
                )
            })
            .collect()
    }

    #[test]
    fn asks_count_tabs_but_work_counts_sessions_and_each_shell() {
        let web = Item {
            live: true,
            ..page(1, 1, 1.)
        };
        let mut rows = [web, web, terminal(2, 0.), terminal(2, 0.), terminal(3, 0.)];
        assert_eq!(
            summary(&rows, REST),
            Summary {
                first: 0,
                total: 3,
                asking: false
            }
        );
        rows[3].terminal = 1;
        assert_eq!(
            summary(&rows, REST),
            Summary {
                first: 3,
                total: 1,
                asking: true
            }
        );
        rows[1].handoff = true;
        rows[0].handoff = true;
        assert_eq!(
            summary(&rows, REST),
            Summary {
                first: 0,
                total: 3,
                asking: true
            }
        );
    }

    #[test]
    fn quiet_attached_sessions_rest_at_the_deadline_and_keep_their_tabs() {
        let quiet = Item {
            live: true,
            attached: true,
            idle: REST,
            ..page(1, 1, 1.)
        };
        let active = Item {
            owner: 2,
            idle: REST - 0.01,
            ..quiet
        };
        let run = Item {
            owner: 3,
            live: true,
            matched: true,
            ..Item::default()
        };
        let rows = [
            quiet,
            active,
            quiet,
            run,
            Item {
                tab: false,
                ..active
            },
        ];
        let workers = workers(&rows, REST);
        assert_eq!(
            workers.iter().map(|w| w.lead).collect::<Vec<_>>(),
            [1, 3, 0]
        );
        assert_eq!(workers[2].tabs, [0, 2]);
        assert_eq!(
            panel(&rows),
            [
                (WORKING, 1, vec![1]),
                (WORKING, 3, vec![]),
                (EARLIER, 0, vec![0, 2])
            ]
        );
        assert_eq!(summary(&[quiet], REST).total, 0);
    }

    #[test]
    fn search_does_not_resurrect_a_filtered_routine_as_a_tabless_run() {
        let page = Item {
            live: true,
            matched: false,
            ..page(1, 0, 3.)
        };
        let routine = Item {
            tab: false,
            matched: true,
            ..page
        };
        assert!(panel(&[page, routine, terminal(0, 0.)]).is_empty());
        assert_eq!(panel(&[routine]), [(WORKING, 0, vec![])]);
    }

    #[test]
    fn newest_per_site_keeps_close_order_and_never_absorbs_a_shell() {
        let rows = [
            page(1, 1, 5.),
            page(1, 2, 9.),
            page(2, 1, 9.),
            page(2, 1, 9.),
            Item {
                shell: true,
                ..page(2, 1, 7.)
            },
            terminal(1, 1.),
            terminal(4, 10.),
            terminal(2, 3.),
            terminal(0, 11.),
        ];
        assert_eq!(
            panel(&rows),
            [
                (ASKS, 5, vec![]),
                (WORKING, 7, vec![]),
                (EARLIER, 6, vec![]),
                (EARLIER, 2, vec![0, 2, 3]),
                (EARLIER, 1, vec![1]),
                (EARLIER, 4, vec![])
            ]
        );
    }

    #[test]
    fn empty_and_unrecognized_terminal_states_have_no_row() {
        assert!(panel(&[]).is_empty());
        assert!(panel(&[terminal(0, 1.), terminal(255, 1.)]).is_empty());
        assert_eq!(summary(&[], REST).total, 0);
    }
}
