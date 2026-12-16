//! Combine command-field matches without copying native suggestions.
//! The host owns eligibility, Unicode matching, URL keys and all actions.
use super::{read, write};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// # Safety
/// Supply count readable scores and count disjoint writable slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_offer_actions(
    scores: *const f64,
    count: usize,
    order: *mut usize,
) {
    let scores = unsafe { read(scores, count) };
    let order = unsafe { write(order, count) };
    for (i, slot) in order.iter_mut().enumerate() {
        *slot = i;
    }
    // Equal scores preserve source order: page, command, target, settings.
    order.sort_by(|&a, &b| scores[b].partial_cmp(&scores[a]).unwrap_or(Ordering::Equal));
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Place {
    blocked: bool,
    completion: bool,
}

/// # Safety
/// Supply count readable place records and count disjoint writable slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_offer_places(
    row: *const Place,
    count: usize,
    open: usize,
    order: *mut usize,
) -> usize {
    let row = unsafe { read(row, count) };
    let out = unsafe { write(order, count) };
    // All inline endings survive trimming, including an ending beyond
    // the first few bookmarks. The remaining budget goes to earlier rows.
    let protected = row.iter().filter(|r| !r.blocked && r.completion).count();
    let mut left = 5usize.saturating_sub(open).max(2).saturating_sub(protected);
    let mut n = 0;
    for (i, p) in row.iter().enumerate() {
        if p.blocked || (!p.completion && left == 0) {
            continue;
        }
        if !p.completion {
            left -= 1;
        }
        out[n] = i;
        n += 1;
    }
    n
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Route {
    source: usize,
    r#use: bool,
}

/// # Safety
/// The two token buffers must be readable and separate from tabs+count
/// writable routes. Zero is a missing or ineligible destination.
#[no_mangle]
pub unsafe extern "C" fn phantom_offer_routes(
    remote: *const usize,
    tabs: usize,
    places: *const usize,
    count: usize,
    out: *mut Route,
) {
    let Some(total) = tabs.checked_add(count) else {
        return;
    };
    let remote = unsafe { read(remote, tabs) };
    let places = unsafe { read(places, count) };
    let out = unsafe { write(out, total) };
    let mut known = HashMap::new();
    for (i, &key) in places.iter().enumerate() {
        known.entry(key).or_insert(i);
    }
    let mut copied = HashSet::new();
    for (i, &key) in remote.iter().enumerate() {
        out[i] = Route {
            source: known.get(&key).copied().unwrap_or(usize::MAX),
            r#use: key != 0 && copied.insert(key),
        };
    }
    // Explicit space jumps always stay. Only suppress a history row if
    // its destination now sits next to one of those jumps.
    for (i, key) in places.iter().enumerate() {
        out[tabs + i] = Route {
            source: i,
            r#use: !copied.contains(key),
        };
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Row {
    site: usize,
    word: usize,
    exact: u8,
    search: bool,
    under: bool,
    kept: bool,
    place: bool,
    engine: bool,
    reader: bool,
    leading: bool,
}

#[repr(C)]
pub struct Plan {
    count: usize,
    lead: isize,
    changed: bool,
}

fn merge(
    row: &[Row],
    local: usize,
    order: &mut [usize],
    shown: usize,
    places_first: usize,
) -> Option<usize> {
    let (existing, web) = row.split_at(local);
    if web.is_empty() || !existing.iter().any(|r| r.search) {
        return None;
    }
    let mut sites = HashSet::new();
    if web.iter().any(|r| r.engine) {
        sites.extend(
            existing
                .iter()
                .filter_map(|r| (r.site != 0).then_some(r.site)),
        );
    }
    let keep = |r: &Row| !r.engine || !sites.contains(&r.site);
    if !web.iter().any(keep) {
        return None;
    }

    // Even a word below the displayed cutoff suppresses a duplicate
    // previous search. A provider's navigation result never does.
    let mut words = HashSet::new();
    if existing.iter().any(|r| r.word != 0) {
        words.extend(
            web.iter()
                .filter_map(|r| (!r.engine && r.word != 0).then_some(r.word)),
        );
    }
    let mut n = 0;
    for (i, r) in existing.iter().enumerate() {
        if r.word == 0 || !words.contains(&r.word) {
            order[n] = i;
            n += 1;
        }
    }
    let Some(block) = order[..n].iter().rposition(|&i| row[i].under) else {
        return Some(n);
    };
    let mut at = block + 1;
    let mut places = 0;
    while at < n {
        let r = &row[order[at]];
        if !r.kept {
            if !r.place || places >= places_first {
                break;
            }
            places += 1;
        }
        at += 1;
    }
    if let Some(last) = order[..n].iter().rposition(|&i| row[i].kept) {
        at = at.max(last + 1);
    }
    // Stage the new indices at the end and rotate them in together.
    let start = n;
    for (i, _) in web
        .iter()
        .enumerate()
        .filter(|(_, r)| !r.engine)
        .take(shown)
        .chain(web.iter().enumerate().filter(|(_, r)| r.engine && keep(r)))
    {
        order[n] = local + i;
        n += 1;
    }
    order[at..n].rotate_right(n - start);
    Some(n)
}

fn compose(
    row: &[Row],
    local: usize,
    lead: isize,
    shown: usize,
    places_first: usize,
    order: &mut [usize],
) -> Plan {
    let mut plan = Plan {
        count: local,
        lead,
        changed: false,
    };
    if let Some(n) = merge(row, local, order, shown, places_first) {
        plan.count = n;
        plan.changed = true;
    } else {
        for (i, index) in order[..local].iter_mut().enumerate() {
            *index = i;
        }
    }
    let order = &mut order[..plan.count];
    let restore = |order: &[usize]| {
        order
            .iter()
            .position(|&i| row[i].leading)
            .map_or(-1, |i| i as isize)
    };
    if plan.changed {
        plan.lead = restore(order);
    }
    if let Some(reader) = order.iter().position(|&i| row[i].reader) {
        if let Some(block) = order.iter().rposition(|&i| row[i].under) {
            if reader as isize != plan.lead && reader > block + 1 {
                order[block + 1..=reader].rotate_right(1);
                plan.changed = true;
                plan.lead = restore(order);
            }
        }
    }
    // Exact commands beat targets, then page actions. This moves a row
    // visually without giving destructive commands implicit Return.
    if let Some((at, _)) = order
        .iter()
        .enumerate()
        .filter(|(_, i)| row[**i].exact != 0)
        .min_by_key(|(_, i)| row[**i].exact)
    {
        if at != 0 {
            order[..=at].rotate_right(1);
            plan.changed = true;
            plan.lead = restore(order);
        }
    }
    plan
}

/// # Safety
/// The input contains local results followed by web suggestions. Output
/// must contain count writable slots disjoint from the input.
#[no_mangle]
pub unsafe extern "C" fn phantom_offer_order(
    row: *const Row,
    count: usize,
    local: usize,
    lead: isize,
    shown: usize,
    places_first: usize,
    order: *mut usize,
) -> Plan {
    unsafe {
        compose(
            read(row, count),
            local.min(count),
            lead,
            shown,
            places_first,
            write(order, count),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranked_actions_are_stable_across_sources() {
        let scores = [2.0, 4.0, 4.0, -0.0, 0.0, 2.0, 3.0];
        let mut order = [0; 7];
        unsafe { phantom_offer_actions(scores.as_ptr(), scores.len(), order.as_mut_ptr()) };
        assert_eq!(order, [1, 2, 6, 0, 5, 3, 4]);
    }

    #[test]
    fn place_budget_matches_tail_removal_with_every_open_and_completion_pattern() {
        let mut order = [0; 7];
        for bits in 0..3usize.pow(7) {
            let row: [Place; 7] = std::array::from_fn(|i| {
                let state = (bits / 3usize.pow(i as u32)) % 3;
                Place {
                    blocked: state == 1,
                    completion: state == 2,
                }
            });
            for open in [0, 1, 2, 3, 7] {
                let mut expected: Vec<_> = (0..row.len()).filter(|&i| !row[i].blocked).collect();
                while expected.len() > 5usize.saturating_sub(open).max(2) {
                    let Some(last) = expected.iter().rposition(|&i| !row[i].completion) else {
                        break;
                    };
                    expected.remove(last);
                }
                let n = unsafe {
                    phantom_offer_places(row.as_ptr(), row.len(), open, order.as_mut_ptr())
                };
                assert_eq!(&order[..n], expected);
            }
        }
    }

    #[test]
    fn remote_copy_reuses_first_history_row_and_suppresses_all_duplicate_destinations() {
        let remote = [0, 2, 2, 3];
        let places = [1, 2, 0, 2];
        let mut out = [Route::default(); 8];
        unsafe { phantom_offer_routes(remote.as_ptr(), 4, places.as_ptr(), 4, out.as_mut_ptr()) };
        assert_eq!(
            out.map(|r| r.r#use),
            [false, true, false, true, true, false, true, false]
        );
        assert_eq!(out[1].source, 1);
        assert_eq!(out[3].source, usize::MAX);
    }

    fn web_row() -> Row {
        Row::default()
    }
    fn search() -> Row {
        Row {
            search: true,
            under: true,
            leading: true,
            ..Default::default()
        }
    }

    #[test]
    fn reader_and_exact_commands_move_without_stealing_return() {
        let row = [
            search(),
            Row {
                under: true,
                ..Default::default()
            },
            Row {
                place: true,
                site: 2,
                ..Default::default()
            },
            Row {
                exact: 2,
                ..Default::default()
            },
            Row {
                kept: true,
                ..Default::default()
            },
            Row {
                exact: 1,
                ..Default::default()
            },
            Row {
                reader: true,
                ..Default::default()
            },
            Row {
                engine: true,
                site: 2,
                ..Default::default()
            },
            Row {
                engine: true,
                site: 4,
                ..Default::default()
            },
            web_row(),
            web_row(),
        ];
        let mut out = [0; 11];
        let result = compose(&row, 7, 0, 1, 3, &mut out);
        assert!(result.changed);
        assert_eq!(result.lead, 1);
        assert_eq!(&out[..result.count], [5, 0, 1, 6, 2, 3, 4, 9, 8]);
    }

    #[test]
    fn previous_search_below_cutoff_drops_and_an_absent_search_disables_web() {
        let mut row = [
            search(),
            Row {
                word: 4,
                ..Default::default()
            },
            web_row(),
            Row {
                word: 4,
                ..Default::default()
            },
        ];
        let mut out = [0; 4];
        let result = compose(&row, 2, 0, 1, 3, &mut out);
        assert_eq!(&out[..result.count], [0, 2]);
        row[0].search = false;
        let result = compose(&row, 2, 0, 1, 3, &mut out);
        assert!(!result.changed);
        assert_eq!(&out[..result.count], [0, 1]);
    }
}
