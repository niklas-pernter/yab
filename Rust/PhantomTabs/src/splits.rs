//! Split edits return row positions. The host owns live pages, copies of
//! filed tabs, and the transaction that publishes a pair and its row.
use crate::{read, write, Pair};
use std::collections::HashSet;

const CREATE: u8 = 0;
const REPLACE: u8 = 1;
const SWAP: u8 = 2;

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Edit {
    anchor: usize,
    moving: usize,
    displaced: usize,
    kept: usize,
    operation: u8,
    leading: bool,
    anchor_filed: bool,
    moving_filed: bool,
}

#[derive(Default)]
#[repr(C)]
pub struct Plan {
    count: usize,
    inherit_moving: bool,
}

fn edit(n: usize, request: Edit, out: &mut [usize]) -> Plan {
    let Edit {
        anchor,
        moving,
        displaced,
        operation,
        ..
    } = request;
    if anchor > n || moving > n || (anchor < n && anchor == moving) {
        return Plan::default();
    }
    if operation == SWAP {
        if anchor == n || moving == n {
            return Plan::default();
        }
        for (i, slot) in out[..n].iter_mut().enumerate() {
            *slot = i;
        }
        out.swap(anchor, moving);
        // The regular pair repair reverses the share when the order changes.
        return Plan {
            count: n,
            inherit_moving: false,
        };
    }

    let replacing = operation == REPLACE;
    if replacing {
        if anchor == n || displaced >= n || displaced == anchor || displaced == moving {
            return Plan::default();
        }
    } else if operation != CREATE {
        return Plan::default();
    }
    // Preserve the order of all other tabs. Copies enter at the anchor,
    // or at the start of Today's tabs when the anchor is itself a copy.
    let mut used = 0;
    let mut at = None;
    for i in 0..n {
        if i == anchor {
            at = Some(used);
        } else if i != moving && !(replacing && i == displaced) {
            out[used] = i;
            used += 1;
        }
    }
    let at = at.unwrap_or_else(|| request.kept.min(used));
    let width = 2 + usize::from(replacing);
    out.copy_within(at..used, at + width);
    let moving = if moving == n { n + 1 } else { moving };
    out[at + usize::from(request.leading)] = anchor;
    out[at + usize::from(!request.leading)] = moving;
    if replacing {
        out[at + 2] = displaced;
    }
    Plan {
        count: used + width,
        inherit_moving: replacing && request.moving_filed && !request.anchor_filed,
    }
}

/// # Safety
/// Lend an exclusive output of count + 2 slots. A zero result rejects a
/// stale edit with missing or colliding halves.
#[no_mangle]
pub unsafe extern "C" fn phantom_split_edit(
    count: usize,
    request: Edit,
    order: *mut usize,
) -> Plan {
    let Some(capacity) = count.checked_add(2) else {
        return Plan::default();
    };
    edit(count, request, unsafe { write(order, capacity) })
}

#[derive(Default, Clone, Copy)]
#[repr(C)]
pub struct Candidate {
    id: [u8; 16],
    touched: f64,
    pin: bool,
    bench: bool,
    agent: bool,
    blank: bool,
}

fn neighbor(row: &[Candidate], active: usize, pairs: &[Pair]) -> usize {
    let Some(page) = row.get(active) else {
        return row.len();
    };
    let paired: HashSet<_> = pairs
        .iter()
        .flat_map(|pair| [pair.first, pair.second])
        .collect();
    let blocked = |tab: &Candidate| tab.pin || tab.bench || tab.agent || paired.contains(&tab.id);
    if blocked(page) {
        return row.len();
    }
    let mut best = row.len();
    for (i, tab) in row.iter().enumerate() {
        if tab.id != page.id
            && !tab.blank
            && !blocked(tab)
            && (best == row.len() || tab.touched > row[best].touched)
        {
            best = i;
        }
    }
    best
}

/// # Safety
/// Borrow count candidates and npairs disjoint split records. Returns count
/// if the new tab has no eligible page to split with.
#[no_mangle]
pub unsafe extern "C" fn phantom_split_neighbor(
    row: *const Candidate,
    count: usize,
    active: usize,
    pairs: *const Pair,
    npairs: usize,
) -> usize {
    unsafe { neighbor(read(row, count), active, read(pairs, npairs)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_creation_and_replacement_matches_sequential_insertion() {
        for n in 0..=9 {
            let mut output = vec![0; n + 2];
            for a in 0..=n {
                for b in 0..=n {
                    if a == b && a < n {
                        continue;
                    }
                    let moving = if b == n { n + 1 } else { b };
                    for leading in [false, true] {
                        let request = Edit {
                            anchor: a,
                            moving: b,
                            leading,
                            kept: 2,
                            ..Edit::default()
                        };
                        let mut expected: Vec<_> = (0..n).filter(|&i| i != b).collect();
                        if a == n {
                            expected.insert(2.min(expected.len()), a);
                        }
                        let at = expected.iter().position(|&i| i == a).unwrap();
                        expected.insert(at + usize::from(!leading), moving);
                        let result = edit(n, request, &mut output);
                        assert_eq!(&output[..result.count], &expected);
                        if a == n {
                            continue;
                        }
                        for old in 0..n {
                            if old == a || old == b {
                                continue;
                            }
                            let mut expected: Vec<_> =
                                (0..n).filter(|&i| i != b && i != old).collect();
                            let at = expected.iter().position(|&i| i == a).unwrap();
                            expected.insert(at + usize::from(!leading), moving);
                            expected.insert(at + 2, old);
                            let replace = Edit {
                                operation: REPLACE,
                                displaced: old,
                                moving_filed: true,
                                ..request
                            };
                            let result = edit(n, replace, &mut output);
                            assert!(result.inherit_moving);
                            assert_eq!(&output[..result.count], &expected);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn swaps_are_reversible_and_stale_edits_are_rejected() {
        let mut out = [0; 8];
        let swap = Edit {
            anchor: 4,
            moving: 2,
            operation: SWAP,
            ..Edit::default()
        };
        let plan = edit(6, swap, &mut out);
        assert_eq!(&out[..plan.count], &[0, 1, 4, 3, 2, 5]);
        for i in 0..6 {
            assert_eq!(out[out[i]], i);
        }
        assert_eq!(edit(6, Edit { moving: 6, ..swap }, &mut out).count, 0);
        assert_eq!(edit(6, Edit { moving: 4, ..swap }, &mut out).count, 0);
        assert_eq!(
            edit(
                6,
                Edit {
                    operation: REPLACE,
                    displaced: 6,
                    ..swap
                },
                &mut out
            )
            .count,
            0
        );
    }

    #[test]
    fn neighbor_excludes_busy_paired_and_blank_pages_and_keeps_the_first_tie() {
        let mut row: Vec<_> = (0..9)
            .map(|i| Candidate {
                id: [i; 16],
                touched: i as f64,
                ..Candidate::default()
            })
            .collect();
        row[0].blank = true;
        row[1].touched = 2.;
        row[3].pin = true;
        row[4].agent = true;
        row[5].bench = true;
        row[6].blank = true;
        let pairs = [Pair {
            first: [7; 16],
            second: [8; 16],
        }];
        assert_eq!(neighbor(&row, 0, &pairs), 1);
        assert_eq!(neighbor(&row, 0, &[]), 8);
        assert_eq!(neighbor(&row, 7, &pairs), row.len());
        assert_eq!(neighbor(&row, 3, &pairs), row.len());
    }
}
