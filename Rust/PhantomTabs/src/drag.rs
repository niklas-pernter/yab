//! Pointer-independent sidebar drag plans. A call borrows just one row
//! snapshot. All native objects and the gesture lifecycle stay in AppKit.
use super::{read, write};

const NONE: usize = usize::MAX;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Row {
    start: usize,
    length: usize,
    run: usize,
    standing: usize,
    kept: bool,
    shown: bool,
    more: bool,
    second: bool,
    bare: bool,
    trail: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Candidate {
    index: usize,
    depth: usize,
    start: usize,
    length: usize,
    kept: bool,
    same: bool,
    nested: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Request {
    from: usize,
    line_rows: usize,
    want: f64,
    deep: isize,
}

#[repr(C)]
#[derive(Debug, PartialEq)]
pub struct Landing {
    choice: usize,
    slot: usize,
}

fn landing(
    row: &[Row],
    options: &[Candidate],
    paths: &[usize],
    tails: &[usize],
    req: Request,
) -> Option<Landing> {
    if !req.want.is_finite() {
        return None;
    }
    let path = |start: usize, len: usize| paths.get(start..start.checked_add(len)?);
    let mut last = vec![NONE; tails.len()];
    for (i, r) in row.iter().enumerate().filter(|(_, r)| r.trail) {
        for &key in path(r.start, r.length)? {
            *last.get_mut(key)? = i;
        }
    }
    let mut first = vec![NONE; tails.len()];
    let mut begun = vec![false; tails.len()];
    let mut slot = 0usize;
    let mut lined = false;
    let mut prefix = Vec::with_capacity(row.len() + 1);
    for (i, r) in row.iter().enumerate() {
        let stand = if r.kept && r.standing > 0 && !*begun.get(r.run)? {
            begun[r.run] = true;
            r.standing
        } else {
            0
        };
        prefix.push((slot, lined, stand));
        if !r.kept && !lined {
            slot = slot.checked_add(req.line_rows)?;
            lined = true;
        }
        slot = slot.checked_add(stand)?;
        for &key in path(r.start, r.length)? {
            if !r.bare && *first.get(key)? == NONE {
                first[key] = i;
                slot = slot.checked_add(1)?;
            }
            if r.trail && *last.get(key)? == i {
                slot = slot.checked_add(tails[key])?;
            }
        }
        slot = slot.checked_add(usize::from(r.shown) + usize::from(r.more))?;
    }
    prefix.push((slot, lined, 0));
    let mut best = Landing {
        choice: NONE,
        slot: 0,
    };
    let mut distance = f64::INFINITY;
    for (choice, c) in options.iter().enumerate() {
        let at = c.index.min(row.len());
        if row.get(at).is_some_and(|r| r.second) {
            continue;
        }
        let (mut slot, lined, stand) = prefix[at];
        if !lined && !c.kept {
            slot = slot.checked_add(req.line_rows)?;
        }
        let chain = path(c.start, c.length)?;
        if c.nested && stand > 0 && chain.first() == Some(&row[at].run) {
            slot = slot.checked_add(stand)?;
        }
        for &key in chain {
            if *first.get(key)? >= at {
                slot = slot.checked_add(1)?;
            }
        }
        let off = (slot as f64 - req.want).abs();
        let mut better = off < distance - 0.001;
        if !better && (off - distance).abs() <= 0.001 && best.choice != NONE {
            let old = &options[best.choice];
            let depth = req.deep as usize;
            better = if req.deep >= 0
                && c.index == old.index
                && c.depth.abs_diff(depth) != old.depth.abs_diff(depth)
            {
                c.depth.abs_diff(depth) < old.depth.abs_diff(depth)
            } else if c.same != old.same {
                c.same
            } else {
                c.index.abs_diff(req.from) < old.index.abs_diff(req.from)
            };
        }
        if better {
            distance = off;
            best = Landing { choice, slot };
        }
    }
    (best.choice != NONE).then_some(best)
}

/// # Safety
/// Provide readable rows, options, paths and folder tails for this call.
#[no_mangle]
pub unsafe extern "C" fn phantom_drag_landing(
    row: *const Row,
    count: usize,
    options: *const Candidate,
    n: usize,
    paths: *const usize,
    length: usize,
    tails: *const usize,
    folders: usize,
    request: Request,
) -> Landing {
    unsafe {
        landing(
            read(row, count),
            read(options, n),
            read(paths, length),
            read(tails, folders),
            request,
        )
    }
    .unwrap_or(Landing {
        choice: NONE,
        slot: 0,
    })
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Shift {
    from: isize,
    to: isize,
    delta: f64,
}

/// # Safety
/// The shifts buffer contains count initialized, writable entries.
#[no_mangle]
pub unsafe extern "C" fn phantom_drag_shifts(
    shifts: *mut Shift,
    count: usize,
    was: isize,
    will: isize,
    step: f64,
    shorter: f64,
) {
    let y = |slot: isize, line: isize| {
        slot as f64 * step
            - if line >= 0 && slot > line {
                shorter
            } else {
                0.0
            }
    };
    for shift in unsafe { write(shifts, count) } {
        shift.delta = y(shift.to, will) - y(shift.from, was);
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Delta {
    x: f64,
    y: f64,
}

/// # Safety
/// The output buffer must contain count writable pin positions.
#[no_mangle]
pub unsafe extern "C" fn phantom_drag_pins(
    out: *mut Delta,
    count: usize,
    from: usize,
    to: usize,
    columns: usize,
    width: f64,
    height: f64,
    gap: f64,
    top: f64,
) {
    if columns == 0 {
        return;
    }
    let x = |i: usize| (i % columns) as f64 * (width + gap) + width / 2.0;
    let y = |i: usize| top + (i / columns) as f64 * (height + gap) + height / 2.0;
    for (i, delta) in unsafe { write(out, count) }.iter_mut().enumerate() {
        let goal = if from < i && i <= to {
            i - 1
        } else if to <= i && i < from {
            i + 1
        } else {
            i
        };
        *delta = Delta {
            x: x(goal) - x(i),
            y: y(goal) - y(i),
        };
    }
}

#[no_mangle]
pub extern "C" fn phantom_drag_scroll(y: f64, top: f64, bottom: f64) -> f64 {
    if !(top..bottom).contains(&y) {
        return 0.0;
    }
    let band = ((bottom - top) / 4.0).min(40.0);
    let a = (1.0 - (y - top) / band).max(0.0);
    let b = (1.0 - (bottom - y) / band).max(0.0);
    (b * b - a * a) * 360.0
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Cell {
    rows: usize,
    targets: usize,
    line: bool,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Target {
    offset: usize,
    staying: bool,
}
#[repr(C)]
#[derive(Debug, PartialEq)]
pub struct Herd {
    index: usize,
    target: usize,
}

fn herd(
    cells: &[Cell],
    targets: &[Target],
    gap: isize,
    y: f64,
    step: f64,
    line_step: f64,
) -> Option<Herd> {
    if !y.is_finite() || step <= 0.0 || line_step <= 0.0 {
        return None;
    }
    let mut slot = 0usize;
    let mut row = y / step;
    for cell in cells {
        if cell.line {
            let top = slot as f64 * step;
            if y > top {
                row = if y < top + line_step {
                    slot as f64 + (y - top) / line_step
                } else {
                    (y + (step - line_step)) / step
                };
            }
        }
        slot = slot.checked_add(cell.rows)?;
    }
    let index = (row.round() as usize).min(slot);
    let mut gap = usize::try_from(gap).ok();
    let mut next = 0usize;
    let mut at = 0usize;
    for cell in cells {
        if gap.is_some_and(|i| at >= i) {
            at = at.checked_add(1)?;
            gap = None;
        }
        for target in targets.get(next..next.checked_add(cell.targets)?)? {
            let radius = if target.staying { 0.6 } else { 0.45 };
            if (row - at.checked_add(target.offset)? as f64).abs() <= radius {
                return Some(Herd {
                    index,
                    target: next,
                });
            }
            next += 1;
        }
        at = at.checked_add(cell.rows)?;
    }
    Some(Herd {
        index,
        target: NONE,
    })
}

/// # Safety
/// The target buffer concatenates each cell's eligible nested targets.
#[no_mangle]
pub unsafe extern "C" fn phantom_drag_herd(
    cells: *const Cell,
    n: usize,
    targets: *const Target,
    count: usize,
    gap: isize,
    y: f64,
    step: f64,
    line_step: f64,
) -> Herd {
    unsafe {
        herd(
            read(cells, n),
            read(targets, count),
            gap,
            y,
            step,
            line_step,
        )
    }
    .unwrap_or(Herd {
        index: NONE,
        target: NONE,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(want: f64) -> Request {
        Request {
            from: 0,
            line_rows: 2,
            want,
            deep: -1,
        }
    }

    #[test]
    fn one_prefix_accounts_for_nested_trails_stands_divider_and_split() {
        let kept = Row {
            length: 2,
            run: 0,
            standing: 1,
            kept: true,
            shown: true,
            trail: true,
            ..Default::default()
        };
        let plain = Row {
            shown: true,
            ..Default::default()
        };
        let row = [
            kept,
            kept,
            plain,
            Row {
                second: true,
                ..Default::default()
            },
            plain,
        ];
        let options = [
            Candidate {
                length: 2,
                nested: true,
                kept: true,
                ..Default::default()
            },
            Candidate {
                index: 2,
                ..Default::default()
            },
            Candidate {
                index: 3,
                ..Default::default()
            },
            Candidate {
                index: 5,
                ..Default::default()
            },
        ];
        let run = |want| landing(&row, &options, &[0, 1], &[1, 2], ask(want));
        assert_eq!(run(3.0), Some(Landing { choice: 0, slot: 3 }));
        assert_eq!(
            run(10.0),
            Some(Landing {
                choice: 1,
                slot: 10
            })
        );
        assert_eq!(
            run(11.0),
            Some(Landing {
                choice: 1,
                slot: 10
            })
        );
        assert_eq!(
            run(1000.0),
            Some(Landing {
                choice: 3,
                slot: 12
            })
        );
        assert_eq!(run(f64::NAN), None);
        assert!(landing(&row, &options, &[0], &[1, 2], ask(3.0)).is_none());
    }

    #[test]
    fn ties_prefer_requested_depth_then_current_membership_and_least_motion() {
        let row = [Row {
            kept: true,
            ..Default::default()
        }; 4];
        let candidates = [
            Candidate {
                index: 4,
                depth: 0,
                kept: true,
                ..Default::default()
            },
            Candidate {
                index: 3,
                depth: 0,
                kept: true,
                same: true,
                ..Default::default()
            },
            Candidate {
                index: 3,
                depth: 2,
                kept: true,
                ..Default::default()
            },
        ];
        let mut request = ask(0.0);
        assert_eq!(
            landing(&row, &candidates, &[], &[], request)
                .unwrap()
                .choice,
            1
        );
        request.deep = 2;
        assert_eq!(
            landing(&row, &candidates, &[], &[], request)
                .unwrap()
                .choice,
            2
        );
        assert_eq!(
            landing(&row, &candidates, &[], &[], ask(f64::MAX))
                .unwrap()
                .choice,
            1
        );
    }

    #[test]
    fn shifting_across_a_short_divider_and_pin_grid_row_wrap() {
        let mut shifts = [
            Shift {
                from: 1,
                to: 3,
                delta: 0.0,
            },
            Shift {
                from: 3,
                to: 1,
                delta: 0.0,
            },
        ];
        unsafe { phantom_drag_shifts(shifts.as_mut_ptr(), 2, 2, 2, 32.0, 14.0) };
        assert_eq!(shifts.map(|s| s.delta), [50.0, -50.0]);
        let mut pins = [Delta::default(); 5];
        unsafe { phantom_drag_pins(pins.as_mut_ptr(), 5, 1, 3, 3, 42.0, 40.0, 4.0, 60.0) };
        assert_eq!(
            pins.map(|p| (p.x, p.y)),
            [(0., 0.), (0., 0.), (-46., 0.), (92., -44.), (0., 0.)]
        );
    }

    #[test]
    fn stack_targets_follow_the_gap_with_larger_staying_radius() {
        let cells = [
            Cell {
                rows: 2,
                targets: 0,
                line: true,
            },
            Cell {
                rows: 2,
                targets: 1,
                line: false,
            },
        ];
        let mut targets = [Target {
            offset: 0,
            staying: false,
        }];
        let plan = |targets: &[Target], y: f64| herd(&cells, targets, 2, y, 30., 12.).unwrap();
        assert_eq!(
            plan(&targets, 72.),
            Herd {
                index: 3,
                target: 0
            }
        );
        assert_eq!(
            plan(&targets, 87.),
            Herd {
                index: 4,
                target: NONE
            }
        );
        targets[0].staying = true;
        assert_eq!(
            plan(&targets, 87.),
            Herd {
                index: 4,
                target: 0
            }
        );
        assert_eq!(
            plan(&targets, 1000.),
            Herd {
                index: 4,
                target: NONE
            }
        );
        assert_eq!(
            plan(&targets, -1000.),
            Herd {
                index: 0,
                target: NONE
            }
        );
    }

    #[test]
    fn scrolling_keeps_quadratic_edges_even_in_a_short_list() {
        assert_eq!(phantom_drag_scroll(10., 10., 50.), -360.);
        assert_eq!(phantom_drag_scroll(15., 10., 50.), -90.);
        assert_eq!(phantom_drag_scroll(30., 10., 50.), 0.);
        assert_eq!(phantom_drag_scroll(45., 10., 50.), 90.);
        assert_eq!(phantom_drag_scroll(9., 10., 50.), 0.);
    }
}
