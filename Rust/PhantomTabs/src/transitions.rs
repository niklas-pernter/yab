//! Plans for moving live tab objects between windows and spaces. No handle
//! crosses the boundary. The host supplies the current access decisions.
use super::{read, write, Pair};
use std::collections::{HashMap, HashSet};
type Id = [u8; 16];

#[repr(C)]
#[derive(Default)]
pub struct PageRoute {
    first: usize,
    last: usize,
    hold_word: bool,
    move_doors: bool,
}

/// Terminal and its workspaces form the suffix of the displayed page order.
/// A repeated key can redirect a spring before it lands. Include both ends
/// and the original page, clamping a pull past either end to the edge.
#[no_mangle]
pub extern "C" fn phantom_page_route(
    count: usize,
    home: usize,
    from: isize,
    toward: isize,
    terminal: usize,
    mail: usize,
) -> PageRoute {
    if home >= count {
        return PageRoute::default();
    }
    let edge = |place: isize| (place.max(0) as usize).min(count - 1);
    let first = home.min(edge(from)).min(edge(toward));
    let last = home.max(edge(from)).max(edge(toward));
    PageRoute {
        first,
        last,
        hold_word: first >= terminal,
        move_doors: (first..=last).contains(&mail),
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Departure {
    id: Id,
    start: usize,
    length: usize,
    movable: bool,
    shared: bool,
    bench: bool,
    requested: bool,
    moving: bool,
    whole: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MovePlan {
    target: usize,
    already_pinned: bool,
}

fn departure(
    row: &mut [Departure],
    pairs: &[Pair],
    paths: &[usize],
    going: &mut [bool],
) -> MovePlan {
    let mut picked: HashSet<_> = row.iter().filter(|r| r.requested).map(|r| r.id).collect();
    // Expand the original selection by one partner, never transitively.
    let mut partners = HashMap::new();
    for p in pairs {
        partners.entry(p.first).or_insert(p.second);
        partners.entry(p.second).or_insert(p.first);
    }
    for r in row.iter().filter(|r| r.requested) {
        if let Some(other) = partners.get(&r.id) {
            picked.insert(*other);
        }
    }
    let mut staying = HashSet::<usize>::new();
    let mut moving = HashSet::new();
    let mut first = row.len();
    let mut left = 0;
    let mut owns = false;
    let mut already_pinned = false;
    for (i, r) in row.iter_mut().enumerate() {
        let wants = picked.contains(&r.id);
        already_pinned |= wants && r.shared;
        r.moving = wants && r.movable && !r.shared;
        r.whole = usize::MAX;
        if r.moving {
            first = first.min(i);
            moving.insert(r.id);
        } else {
            owns |= !r.bench;
            left += 1;
            staying.extend(&paths[r.start..r.start + r.length]);
        }
    }
    // A parent can travel only if no remaining tab is underneath it.
    for r in row.iter_mut().filter(|r| r.moving) {
        if let Some(&whole) = paths[r.start..r.start + r.length]
            .iter()
            .find(|&&id| !staying.contains(&id))
        {
            r.whole = whole;
        }
    }
    for (p, flag) in pairs.iter().zip(going) {
        *flag = moving.contains(&p.first) && moving.contains(&p.second);
    }
    MovePlan {
        target: if owns {
            first.min(left - 1)
        } else {
            usize::MAX
        },
        already_pinned,
    }
}

/// # Safety
/// Supply count exclusive row records, npairs pairs and distinct writable
/// flags, plus npaths folder indices. Every path must lie within that slice.
#[no_mangle]
pub unsafe extern "C" fn phantom_departure(
    row: *mut Departure,
    count: usize,
    pairs: *const Pair,
    npairs: usize,
    paths: *const usize,
    npaths: usize,
    going: *mut bool,
) -> MovePlan {
    let row = unsafe { write(row, count) };
    if row
        .iter()
        .any(|r| r.start > npaths || r.length > npaths - r.start)
    {
        return MovePlan {
            target: usize::MAX,
            already_pinned: false,
        };
    }
    unsafe {
        departure(
            row,
            read(pairs, npairs),
            read(paths, npaths),
            write(going, npairs),
        )
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Arrival {
    pin: bool,
    kept: bool,
    discard: bool,
    active: bool,
}

#[repr(C)]
pub struct Merge {
    count: usize,
    kept_active: bool,
}

// Existing tabs keep their relative order, even during a drag with a
// transiently interleaved pin. With an empty prefix this also restores a
// saved session in pin, kept and ordinary order.
fn merge(row: &[Arrival], existing: usize, top: bool, out: &mut [usize]) -> Merge {
    let split = existing.min(row.len());
    let mut after_pins = 0;
    let mut after_kept = 0;
    for (i, tab) in row[..split].iter().enumerate() {
        if tab.discard {
            continue;
        }
        if tab.pin {
            after_pins = i + 1;
        }
        if tab.kept || tab.pin {
            after_kept = i + 1;
        }
    }
    let mut count = 0;
    let mut kept_active = false;
    let mut emit = |i: usize| {
        if i >= split || !row[i].discard {
            out[count] = i;
            count += 1;
            kept_active |= row[i].active;
        }
    };
    let incoming = split..row.len();
    (0..after_pins).for_each(&mut emit);
    incoming.clone().filter(|&i| row[i].pin).for_each(&mut emit);
    (after_pins..after_kept).for_each(&mut emit);
    incoming
        .clone()
        .filter(|&i| !row[i].pin && row[i].kept)
        .for_each(&mut emit);
    if !top {
        (after_kept..split).for_each(&mut emit)
    }
    incoming
        .filter(|&i| !row[i].pin && !row[i].kept)
        .for_each(&mut emit);
    if top {
        (after_kept..split).for_each(&mut emit)
    }
    Merge { count, kept_active }
}

/// # Safety
/// The input is the existing row followed by the arrivals. Lend count
/// readable entries and count independent, writable output slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_arrival(
    row: *const Arrival,
    count: usize,
    existing: usize,
    top: bool,
    out: *mut usize,
) -> Merge {
    unsafe { merge(read(row, count), existing, top, write(out, count)) }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Source {
    id: Id,
    parent: Id,
    linked: bool,
    available: bool,
    gone: bool,
    eligible: bool,
}

// Repeatedly scanning every tab for each open child used quadratic work
// for a row of links. Include detached windows and ignore closed sources.
fn changes(row: &[Source], out: &mut [usize]) -> usize {
    let live: HashSet<_> = row.iter().filter(|t| !t.gone).map(|t| t.id).collect();
    let mut count = 0;
    for (i, t) in row.iter().enumerate() {
        if !t.linked {
            continue;
        }
        let available = t.eligible && !t.gone && t.parent != t.id && live.contains(&t.parent);
        if t.available != available {
            out[count] = i;
            count += 1
        }
    }
    count
}
/// # Safety
/// Lend count source records and count disjoint writable slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_sources(
    row: *const Source,
    count: usize,
    out: *mut usize,
) -> usize {
    unsafe { changes(read(row, count), write(out, count)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_headers_follow_the_entire_traversed_range() {
        // Ordinary, Mail, Terminal, Workspace 1, Workspace 2.
        let route = |home, from, toward| phantom_page_route(5, home, from, toward, 2, 1);
        let click = route(4, 4, 2);
        assert_eq!((click.first, click.last), (2, 4));
        assert!(click.hold_word && !click.move_doors);
        assert!(route(3, 3, 4).hold_word);
        assert!(route(4, 4, 5).hold_word);
        let reverse = route(2, 2, 1);
        assert!(!reverse.hold_word && reverse.move_doors);
        let redirected = route(3, 0, 4);
        assert!(!redirected.hold_word && redirected.move_doors);
        assert!(!phantom_page_route(5, 4, 4, 5, 5, 5).hold_word);
        assert_eq!(route(0, 0, -1).first, 0);
        assert!(!phantom_page_route(0, 0, 0, 0, 0, 0).hold_word);
    }

    #[test]
    fn a_partial_pair_cannot_carry_a_restricted_tab() {
        let paths = [0, 1, 0, 2];
        let mut row = [0u8, 1, 2, 3, 4].map(|i| Departure {
            id: [i; 16],
            start: if i < 2 { 0 } else { 2 },
            length: 2,
            movable: i != 3,
            requested: i == 0 || i == 2 || i == 4,
            shared: i == 4,
            ..Default::default()
        });
        let pairs = [
            Pair {
                first: [0; 16],
                second: [1; 16],
            },
            Pair {
                first: [2; 16],
                second: [3; 16],
            },
        ];
        let mut going = [false; 2];
        let result = departure(&mut row, &pairs, &paths, &mut going);
        assert_eq!(going, [true, false]);
        assert_eq!(row.map(|t| t.moving), [true, true, true, false, false]);
        assert_eq!(row[0].whole, 1);
        assert_eq!(row[1].whole, 1);
        assert_eq!(row[2].whole, usize::MAX);
        assert_eq!(result.target, 0);
        assert!(result.already_pinned);
    }

    #[test]
    fn source_availability_filters_stale_self_and_ineligible_links() {
        let mut row = [0u8, 1, 2, 3, 4, 5].map(|i| Source {
            id: [i; 16],
            parent: [0; 16],
            linked: true,
            available: i != 1,
            gone: i == 3,
            eligible: i != 2,
        });
        row[4].parent = [3; 16];
        let mut out = [0; 6];
        let n = changes(&row, &mut out);
        assert_eq!(&out[..n], &[0, 1, 2, 3, 4]);
        row[0].gone = true;
        assert_eq!(changes(&row, &mut out), 5);
    }

    #[test]
    fn merge_matches_stable_insertion_with_interleaved_pins() {
        for bits in 0..4usize.pow(6) {
            let row: Vec<_> = (0..6)
                .map(|i| {
                    let flag = bits >> (2 * i) & 3;
                    Arrival {
                        pin: flag == 1,
                        kept: flag == 2,
                        discard: flag == 3,
                        active: i == 1,
                    }
                })
                .collect();
            for top in [false, true] {
                let mut expected: Vec<_> = (0..3).filter(|&i| !row[i].discard).collect();
                let pins = expected
                    .iter()
                    .rposition(|&i| row[i].pin)
                    .map_or(0, |i| i + 1);
                expected.splice(pins..pins, (3..6).filter(|&i| row[i].pin));
                let kept = expected
                    .iter()
                    .rposition(|&i| row[i].pin || row[i].kept)
                    .map_or(0, |i| i + 1);
                expected.splice(kept..kept, (3..6).filter(|&i| row[i].kept));
                let today = if top {
                    expected
                        .iter()
                        .rposition(|&i| row[i].pin || row[i].kept)
                        .map_or(0, |i| i + 1)
                } else {
                    expected.len()
                };
                expected.splice(
                    today..today,
                    (3..6).filter(|&i| !row[i].pin && !row[i].kept),
                );
                let mut out = [0; 6];
                let plan = merge(&row, 3, top, &mut out);
                assert_eq!(&out[..plan.count], expected);
                assert_eq!(plan.kept_active, !row[1].discard);
            }
        }
    }
}
