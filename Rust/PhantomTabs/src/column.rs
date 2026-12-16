//! Sidebar projection. Keep stable native objects in Swift and plan all
//! row order, disclosure, drag slots and vertical geometry in one pass.
use super::{read, rows::RowTab, write, Pair};
use std::collections::{HashMap, HashSet};
type Id = [u8; 16];
const NONE: usize = usize::MAX;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Span {
    start: usize,
    count: usize,
}

impl Span {
    fn get<T>(self, all: &[T]) -> Option<&[T]> {
        all.get(self.start..self.start.checked_add(self.count)?)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Tab {
    id: Id,
    heads: Span,
    ahead: Span,
    today: Span,
    pin: bool,
    kept: bool,
    shown: bool,
    listed: bool,
    more: bool,
    hide_more: bool,
    folded: bool,
    out: bool,
    dust: bool,
    pinning: bool,
    skip: bool,
    target: bool,
    held: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Head {
    present: bool,
    hidden: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Trail {
    members: Span,
    empty: Span,
    depth: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Shape {
    block: Span,
    today: Span,
    row: f64,
    line: f64,
    gap: f64,
    insertion: isize,
    lined: bool,
    force_line: bool,
    cells: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Row {
    slot: usize,
    mate: usize,
    y: f64,
    height: f64,
    kind: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Side {
    pair: usize,
    mate: usize,
    second: bool,
    tucked: bool,
}

impl Default for Side {
    fn default() -> Self {
        Self {
            pair: NONE,
            mate: NONE,
            second: false,
            tucked: false,
        }
    }
}

// A travelling pin can complete a parked square. Only a partner from the
// original parked row can be drawn in the arriving space's split row.
fn sides(
    row: impl Iterator<Item = (Id, bool)> + Clone,
    original: usize,
    pairs: &[Pair],
) -> Vec<Side> {
    if pairs.is_empty() {
        return vec![Side::default(); row.count()];
    }
    let mut pins = HashSet::new();
    let mut slots = HashMap::new();
    for (i, (id, pin)) in row.clone().enumerate() {
        if pin {
            pins.insert(id);
        }
        if i < original {
            slots.entry(id).or_insert(i);
        }
    }
    let mut by_id = HashMap::with_capacity(pairs.len() * 2);
    for (pair, link) in pairs.iter().enumerate() {
        by_id.entry(link.first).or_insert(Side {
            pair,
            mate: slots.get(&link.second).copied().unwrap_or(NONE),
            second: false,
            tucked: false,
        });
        by_id.entry(link.second).or_insert(Side {
            pair,
            mate: slots.get(&link.first).copied().unwrap_or(NONE),
            second: true,
            tucked: pins.contains(&link.first) && pins.contains(&link.second),
        });
    }
    row.map(|(id, _)| by_id.get(&id).copied().unwrap_or_default())
        .collect()
}

/// # Safety
/// Readable row and pair snapshots, disjoint from count writable sides.
#[no_mangle]
pub unsafe extern "C" fn phantom_column_parked(
    row: *const RowTab,
    count: usize,
    original: usize,
    pairs: *const Pair,
    npairs: usize,
    out: *mut Side,
) {
    let row = unsafe { read(row, count) };
    let sides = sides(row.iter().map(|r| (r.id, r.pin)), original, unsafe {
        read(pairs, npairs)
    });
    unsafe { write(out, count) }.copy_from_slice(&sides);
}

#[derive(Clone, Copy)]
enum Cell {
    Tab(usize),
    Empty(usize),
    Line,
    Gap,
}

struct Snapshot<'a> {
    row: &'a [Tab],
    sides: Vec<Side>,
    heads: &'a [Head],
    trails: &'a [Trail],
    members: &'a [Id],
    shape: Shape,
}

impl Snapshot<'_> {
    fn cells(&self, capacity: usize) -> Option<Vec<Cell>> {
        let visible = self.row.iter().enumerate().filter(|(i, t)| {
            !t.pin && !self.sides[*i].second && (t.shown || t.listed || t.heads.count != 0)
        });
        // Index each visible member once instead of searching the entire
        // column backwards for every folder that has trailing empties.
        let mut ends = Vec::new();
        if !self.trails.is_empty() {
            let last: HashMap<_, _> = visible.clone().map(|(i, t)| (t.id, i)).collect();
            for trail in self.trails {
                let ids = trail.members.get(self.members)?;
                if let Some(&i) = ids.iter().filter_map(|id| last.get(id)).max() {
                    ends.push((i, trail.depth, trail.empty));
                }
            }
            // Popping equal endpoints draws the deepest child first.
            ends.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        }
        let mut cells = Vec::with_capacity(self.row.len());
        let empty = |cells: &mut Vec<Cell>, span: Span| -> Option<()> {
            if span.count > capacity.saturating_sub(cells.len()) {
                return None;
            }
            cells.extend((span.start..span.start.checked_add(span.count)?).map(Cell::Empty));
            Some(())
        };
        let mut begun = HashSet::new();
        let mut line = false;
        for (i, t) in visible {
            if !t.kept && !line {
                empty(&mut cells, self.shape.block)?;
                cells.push(Cell::Line);
                line = true;
            }
            if t.kept && t.ahead.count > 0 && begun.insert(t.ahead.start) {
                empty(&mut cells, t.ahead)?;
            }
            empty(&mut cells, t.today)?;
            if !t.out {
                cells.push(Cell::Tab(i));
            }
            while let Some(&(at, _, nests)) = ends.last() {
                if at != i {
                    break;
                }
                empty(&mut cells, nests)?;
                ends.pop();
            }
        }
        if !line {
            empty(&mut cells, self.shape.block)?;
            cells.push(Cell::Line);
        }
        empty(&mut cells, self.shape.today)?;
        // Drag coordinates count the original disclosure rows, even while
        // a carried row, a cleared task or the line is animating away.
        if let Ok(goal) = usize::try_from(self.shape.insertion) {
            let mut y = 0;
            let mut at = cells.len();
            for (i, cell) in cells.iter().enumerate() {
                let rows = match *cell {
                    Cell::Tab(j) => {
                        let t = &self.row[j];
                        if t.skip {
                            continue;
                        }
                        t.heads.count + usize::from(t.shown) + usize::from(t.more)
                    }
                    Cell::Line if self.shape.lined => 2,
                    _ => 1,
                };
                if y >= goal {
                    at = i;
                    break;
                }
                y += rows;
            }
            cells.insert(at, Cell::Gap);
        }
        Some(cells)
    }

    fn layout(&self, out: &mut [Row]) -> Option<usize> {
        let cells = self.cells(out.len())?;
        let s = self.shape;
        let line = s.force_line
            || s.today.count > 0
            || self
                .row
                .iter()
                .any(|t| !t.pin && !t.kept && !t.dust && !t.pinning);
        let held = self.row.iter().position(|t| t.held);
        let mut n = 0;
        let mut y = 0.0;
        let mut emit = |kind: u8, slot: usize, shown: bool, folded: bool| -> Option<()> {
            let height = if s.cells || !shown || folded {
                0.0
            } else if kind == 2 {
                s.line
            } else {
                s.row
            };
            let mate = if matches!(kind, 0 | 8) {
                self.sides[slot].mate
            } else {
                NONE
            };
            *out.get_mut(n)? = Row {
                kind,
                slot,
                mate,
                y,
                height,
            };
            n += 1;
            if shown || folded {
                y += height + s.gap;
            }
            Some(())
        };
        for cell in cells {
            match cell {
                Cell::Empty(slot) => emit(1, slot, true, false)?,
                Cell::Line => {
                    emit(2, 0, line, false)?;
                    if !s.cells {
                        emit(4, 0, true, false)?;
                    }
                }
                Cell::Gap => emit(3, 0, true, false)?,
                Cell::Tab(slot) if s.cells => emit(0, slot, true, false)?,
                Cell::Tab(slot) => {
                    let t = self.row[slot];
                    if t.held {
                        continue;
                    }
                    if let Some(other) = held.filter(|_| t.target) {
                        emit(7, slot, true, false)?;
                        emit(8, slot, true, false)?;
                        emit(8, other, true, false)?;
                        continue;
                    }
                    for (i, head) in t.heads.get(self.heads)?.iter().enumerate() {
                        if head.present {
                            emit(5, t.heads.start + i, !head.hidden, false)?;
                        }
                    }
                    if t.shown && !t.dust {
                        emit(0, slot, true, t.folded)?;
                    }
                    if t.more {
                        emit(6, slot, !t.hide_more, false)?;
                    }
                }
            }
        }
        Some(n)
    }
}

/// # Safety
/// Pass non-overlapping snapshots of the stated sizes and capacity
/// writable rows. Invalid spans or insufficient capacity return SIZE_MAX.
#[no_mangle]
pub unsafe extern "C" fn phantom_column_layout(
    row: *const Tab,
    count: usize,
    pairs: *const Pair,
    npairs: usize,
    heads: *const Head,
    nheads: usize,
    trails: *const Trail,
    ntrails: usize,
    members: *const Id,
    nmembers: usize,
    shape: Shape,
    out: *mut Row,
    capacity: usize,
) -> usize {
    let row = unsafe { read(row, count) };
    let snapshot = Snapshot {
        row,
        sides: sides(row.iter().map(|r| (r.id, r.pin)), count, unsafe {
            read(pairs, npairs)
        }),
        heads: unsafe { read(heads, nheads) },
        trails: unsafe { read(trails, ntrails) },
        members: unsafe { read(members, nmembers) },
        shape,
    };
    snapshot
        .layout(unsafe { write(out, capacity) })
        .unwrap_or(NONE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: u8) -> Tab {
        Tab {
            id: [id; 16],
            shown: true,
            ..Default::default()
        }
    }
    fn span(start: usize, count: usize) -> Span {
        Span { start, count }
    }
    fn plan<'a>(row: &'a [Tab], pairs: &[Pair]) -> Snapshot<'a> {
        Snapshot {
            row,
            sides: sides(row.iter().map(|r| (r.id, r.pin)), row.len(), pairs),
            heads: &[],
            trails: &[],
            members: &[],
            shape: Shape {
                row: 30.0,
                line: 12.0,
                gap: 4.0,
                insertion: -1,
                lined: true,
                ..Default::default()
            },
        }
    }
    fn sequence(plan: &Snapshot<'_>) -> Vec<(u8, usize)> {
        let mut out = [Row::default(); 32];
        let n = plan.layout(&mut out).unwrap();
        out[..n].iter().map(|r| (r.kind, r.slot)).collect()
    }

    #[test]
    fn empty_runs_stand_once_and_nested_trails_follow_the_last_visible_member() {
        let mut row = [tab(0), tab(1), tab(2), tab(3), tab(4)];
        for t in &mut row[..4] {
            t.kept = true;
            t.ahead = span(0, 1);
        }
        row[0].pin = true;
        row[3].shown = false;
        row[4].today = span(4, 1);
        let members = [row[1].id, row[2].id, row[3].id];
        let trails = [
            Trail {
                members: span(0, 3),
                empty: span(1, 1),
                depth: 1,
            },
            Trail {
                members: span(1, 2),
                empty: span(2, 1),
                depth: 2,
            },
        ];
        let mut plan = plan(&row, &[]);
        plan.members = &members;
        plan.trails = &trails;
        plan.shape.block = span(3, 1);
        plan.shape.today = span(5, 1);
        plan.shape.cells = true;
        assert_eq!(
            sequence(&plan),
            [
                (1, 0),
                (0, 1),
                (0, 2),
                (1, 2),
                (1, 1),
                (1, 3),
                (2, 0),
                (1, 4),
                (0, 4),
                (1, 5)
            ]
        );
        plan.members = &members[..1];
        assert!(plan.layout(&mut [Row::default(); 32]).is_none());
    }

    #[test]
    fn drag_counts_original_heads_and_more_before_collapsing_folded_and_dusted_rows() {
        let mut row = [tab(0), tab(1), tab(2), tab(3)];
        row[0].kept = true;
        row[0].heads = span(0, 2);
        row[0].more = true;
        row[0].hide_more = true;
        row[0].folded = true;
        row[1].skip = true;
        row[1].dust = true;
        row[2].pinning = true;
        row[3].out = true;
        row[3].pinning = true;
        let mut plan = plan(&row, &[]);
        plan.heads = &[
            Head {
                present: true,
                hidden: false,
            },
            Head {
                present: true,
                hidden: true,
            },
        ];
        plan.shape.insertion = 6;
        assert_eq!(
            sequence(&plan),
            [
                (5, 0),
                (5, 1),
                (0, 0),
                (6, 0),
                (2, 0),
                (4, 0),
                (3, 0),
                (0, 2)
            ]
        );
        let mut out = [Row::default(); 8];
        assert_eq!(plan.layout(&mut out), Some(8));
        assert_eq!(
            out.map(|r| r.y),
            [0.0, 34.0, 34.0, 38.0, 38.0, 38.0, 72.0, 106.0]
        );
        assert_eq!(
            out.map(|r| r.height),
            [30.0, 0.0, 0.0, 0.0, 0.0, 30.0, 30.0, 30.0]
        );
        plan.shape.force_line = true;
        assert!(plan.layout(&mut out[..7]).is_none());
        assert_eq!(plan.layout(&mut out), Some(8));
        assert_eq!(out[6].y, 88.0);
    }

    #[test]
    fn forming_folder_keeps_both_splits_and_never_duplicates_the_held_tab() {
        let mut row = [tab(0), tab(1), tab(2), tab(3)];
        row[0].held = true;
        row[2].target = true;
        let pairs = [
            Pair {
                first: row[0].id,
                second: row[1].id,
            },
            Pair {
                first: row[2].id,
                second: row[3].id,
            },
        ];
        let plan = plan(&row, &pairs);
        let mut out = [Row::default(); 5];
        assert_eq!(plan.layout(&mut out), Some(5));
        assert_eq!(out.map(|r| r.kind), [2, 4, 7, 8, 8]);
        assert_eq!((out[3].slot, out[3].mate), (2, 3));
        assert_eq!((out[4].slot, out[4].mate), (0, 1));
    }

    #[test]
    fn travelling_pin_can_complete_a_parked_square_without_loaning_a_split_partner() {
        let row = [
            RowTab {
                id: [1; 16],
                pin: true,
            },
            RowTab {
                id: [2; 16],
                pin: false,
            },
            RowTab {
                id: [3; 16],
                pin: true,
            },
        ];
        let pairs = [Pair {
            first: row[0].id,
            second: row[2].id,
        }];
        let mut out = [Side::default(); 3];
        unsafe { phantom_column_parked(row.as_ptr(), 3, 2, pairs.as_ptr(), 1, out.as_mut_ptr()) };
        assert_eq!(out[0].mate, NONE);
        assert_eq!(out[1].pair, NONE);
        assert!(out[2].tucked && out[2].second);
        assert_eq!(out[2].mate, 0);
    }
}
