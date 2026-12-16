//! Horizontal tab geometry. Swift keeps typography, tab identities and
//! gestures. Indices and measurements live only for this layout pass.
use super::{read, write};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Widths {
    outer: f64,
    inner: f64,
    active_inner: f64,
    active_outer: f64,
    content: f64,
}

#[no_mangle]
pub extern "C" fn phantom_strip_widths(
    room: f64,
    outer: usize,
    inner: usize,
    fixed: f64,
    active_inside: bool,
    active_outside: bool,
    full: f64,
    titled: f64,
    minimum: f64,
) -> Widths {
    let active_in = usize::from(active_inside && inner > 0) as f64;
    let active_out = usize::from(active_outside && outer > 0) as f64;
    let (outer, inner) = (outer as f64, inner as f64);
    let ordinary_in = inner - active_in;
    let ordinary_out = outer - active_out;
    let mut shortage = (fixed + (outer + inner) * full - room).max(0.0);
    let mut shrink = |width: f64, count: f64, range: f64| {
        if count == 0.0 {
            return width;
        }
        let used = shortage.min(count * range);
        shortage -= used;
        width - used / count
    };
    // First shrink folder titles, then loose titles. Once titles stop
    // fitting, only the inactive tabs can shrink to their icons.
    let active_inner = shrink(full, inner, full - titled);
    let active_outer = shrink(full, outer, full - titled);
    let inner = shrink(active_inner, ordinary_in, titled - minimum);
    let outer = shrink(active_outer, ordinary_out, titled - minimum);
    let content = fixed
        + ordinary_out * outer
        + active_out * active_outer
        + ordinary_in * inner
        + active_in * active_inner;
    Widths {
        outer,
        inner,
        active_inner,
        active_outer,
        content,
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Tab {
    start: usize,
    length: usize,
    x: f64,
    pin: bool,
    kept: bool,
    shown: bool,
    more: bool,
    active: bool,
    away: bool,
    held: bool,
    grouped: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Folder {
    width: f64,
    x: f64,
    placed: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Empty {
    slot: usize,
    width: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Plan {
    widths: Widths,
    gap: f64,
    pin: f64,
    more: f64,
    start: usize,
    length: usize,
    planned: bool,
    pinned: bool,
    kept: bool,
    out: bool,
}

#[derive(Default)]
struct Divider {
    kept: bool,
    drawn: bool,
}

impl Divider {
    fn before(&mut self, pin: bool, kept: bool) -> bool {
        if pin || self.drawn {
            return false;
        }
        if kept {
            self.kept = true;
        } else if self.kept {
            self.drawn = true;
            return true;
        }
        false
    }
}

fn append_empties(folders: &mut [Folder], empty: &[Empty], x: &mut f64, gap: f64) -> Option<()> {
    for e in empty {
        let folder = folders.get_mut(e.slot)?;
        folder.x = *x;
        folder.placed = true;
        *x += e.width + gap;
    }
    Some(())
}

fn layout(
    tabs: &mut [Tab],
    folders: &mut [Folder],
    paths: &[usize],
    empty: &[Empty],
    p: Plan,
) -> Option<()> {
    let mut x = 0.0;
    let mut line = Divider {
        kept: !empty.is_empty(),
        drawn: false,
    };
    for folder in folders.iter_mut() {
        folder.placed = false;
    }
    for tab in tabs {
        if tab.away {
            continue;
        }
        let moved = tab.held || tab.grouped;
        let pin = if moved && p.planned {
            p.pinned
        } else {
            tab.pin
        };
        if line.before(pin, if moved { p.kept } else { tab.kept }) {
            append_empties(folders, empty, &mut x, p.gap)?;
            let divider = folders.first_mut()?;
            divider.x = x;
            divider.placed = true;
            x += divider.width + p.gap;
        }
        // Moving a selection replaces the complete old ancestry with
        // the target's. Only the held tab loses its outgoing More pill.
        let (start, length, shown) = if moved && !pin {
            (p.start, p.length, true)
        } else if moved && p.out {
            (0, 0, true)
        } else {
            (tab.start, tab.length, tab.shown)
        };
        for &index in paths.get(start..start.checked_add(length)?)? {
            let folder = folders.get_mut(index)?;
            if !folder.placed {
                folder.x = x;
                folder.placed = true;
                x += folder.width;
                x += p.gap;
            }
        }
        tab.x = x;
        if !shown {
            continue;
        }
        let width = match (pin, length != 0, tab.active) {
            (true, _, _) => p.pin,
            (_, true, true) => p.widths.active_inner,
            (_, true, false) => p.widths.inner,
            (_, false, true) => p.widths.active_outer,
            (_, false, false) => p.widths.outer,
        };
        x += width + p.gap;
        if tab.more && !(tab.held && p.out) {
            x += p.more + p.gap;
        }
    }
    if !line.drawn {
        append_empties(folders, empty, &mut x, p.gap)?;
    }
    Some(())
}

/// # Safety
/// All buffers must be initialized for the indicated lengths. The two
/// mutable buffers must be exclusive for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn phantom_strip_layout(
    tabs: *mut Tab,
    count: usize,
    folders: *mut Folder,
    nfolders: usize,
    paths: *const usize,
    length: usize,
    empty: *const Empty,
    nempty: usize,
    plan: Plan,
) -> bool {
    unsafe {
        layout(
            write(tabs, count),
            write(folders, nfolders),
            read(paths, length),
            read(empty, nempty),
            plan,
        )
        .is_some()
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Item {
    slot: usize,
    kind: u8,
}

fn items(tabs: &[Tab], heads: usize, output: &mut [Item]) -> Option<usize> {
    let mut line = Divider::default();
    let mut used = 0;
    let mut emit = |slot, kind| {
        *output.get_mut(used)? = Item { slot, kind };
        used += 1;
        Some(())
    };
    for (slot, tab) in tabs.iter().enumerate() {
        if line.before(tab.pin, tab.kept) {
            emit(slot, 3)?;
        }
        if tab.pin {
            emit(slot, 0)?;
            continue;
        }
        let end = tab.start.checked_add(tab.length)?;
        if end > heads {
            return None;
        }
        for head in tab.start..end {
            emit(head, 1)?;
        }
        if tab.shown {
            emit(slot, 0)?;
        }
        if tab.more {
            emit(slot, 2)?;
        }
    }
    Some(used)
}

/// # Safety
/// Tabs must be readable and output exclusively writable and initialized
/// for their respective lengths.
#[no_mangle]
pub unsafe extern "C" fn phantom_strip_items(
    tabs: *const Tab,
    count: usize,
    heads: usize,
    output: *mut Item,
    capacity: usize,
) -> usize {
    unsafe { items(read(tabs, count), heads, write(output, capacity)).unwrap_or(usize::MAX) }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Point {
    key: isize,
    value: f64,
    folder: bool,
}

fn points(input: &mut [Point]) -> usize {
    // A folder wins its slot. Otherwise use the leading half of a split,
    // never its partner. Stable ordering preserves both tie breaks.
    input.sort_by_key(|p| p.key);
    let mut count = 0;
    for i in 0..input.len() {
        let p = input[i];
        if count == 0 || input[count - 1].key != p.key {
            input[count] = p;
            count += 1;
        } else if p.folder {
            input[count - 1] = p;
        }
    }
    count
}

/// # Safety
/// Input is an exclusive initialized array of count points.
#[no_mangle]
pub unsafe extern "C" fn phantom_strip_points(input: *mut Point, count: usize) -> usize {
    points(unsafe { write(input, count) })
}

fn slot(points: &[Point], leading: f64, stride: f64) -> f64 {
    let Some(first) = points.first() else {
        return 0.0;
    };
    let mut a = first;
    if leading > first.value {
        for b in &points[1..] {
            if leading < b.value {
                return a.key as f64
                    + (leading - a.value) / (b.value - a.value).max(1.0)
                        * (b.key as f64 - a.key as f64);
            }
            a = b;
        }
    }
    a.key as f64 + (leading - a.value) / stride
}

/// # Safety
/// Input is a readable initialized array of count compacted points.
#[no_mangle]
pub unsafe extern "C" fn phantom_strip_slot(
    input: *const Point,
    count: usize,
    leading: f64,
    stride: f64,
) -> f64 {
    slot(unsafe { read(input, count) }, leading, stride)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> Plan {
        Plan {
            widths: Widths {
                outer: 90.0,
                inner: 40.0,
                active_inner: 80.0,
                active_outer: 100.0,
                content: 0.0,
            },
            pin: 32.0,
            more: 72.0,
            gap: 4.0,
            ..Plan::default()
        }
    }

    fn tab() -> Tab {
        Tab {
            shown: true,
            ..Tab::default()
        }
    }
    fn head(width: f64) -> Folder {
        Folder {
            width,
            ..Folder::default()
        }
    }

    #[test]
    fn minimum_width_overflows_and_protects_active_titles() {
        let widths = phantom_strip_widths(12.0, 2, 3, 11.0, true, true, 186.0, 80.0, 36.0);
        assert_eq!((widths.outer, widths.inner), (36.0, 36.0));
        assert_eq!(
            (widths.active_outer, widths.active_inner, widths.content),
            (80.0, 80.0, 279.0)
        );
        let none = phantom_strip_widths(0.0, 0, 0, 11.0, true, true, 186.0, 80.0, 36.0);
        assert_eq!((none.outer, none.inner, none.content), (186.0, 186.0, 11.0));
    }

    #[test]
    fn nested_heads_once_folded_tab_keeps_anchor_and_empty_precedes_divider() {
        let nested = Tab {
            kept: true,
            length: 2,
            ..tab()
        };
        let mut tabs = [
            Tab {
                away: true,
                ..tab()
            },
            Tab { pin: true, ..tab() },
            Tab {
                shown: false,
                ..nested
            },
            Tab {
                active: true,
                more: true,
                ..nested
            },
            nested,
            tab(),
            tab(),
        ];
        let mut heads = [head(12.0), head(48.0), head(65.0), head(90.0)];
        let empty = [Empty {
            slot: 3,
            width: 50.0,
        }];
        layout(&mut tabs, &mut heads, &[1, 2], &empty, plan()).unwrap();
        assert_eq!(tabs.map(|t| t.x), [0., 0., 157., 157., 317., 431., 525.]);
        assert_eq!(heads.map(|h| h.x), [415., 36., 88., 361.]);
    }

    #[test]
    fn group_lands_together_and_only_held_tab_drops_more() {
        let moved = Tab {
            grouped: true,
            shown: false,
            more: true,
            ..tab()
        };
        let mut tabs = [
            Tab {
                held: true,
                ..moved
            },
            moved,
            tab(),
        ];
        let p = Plan {
            planned: true,
            kept: true,
            out: true,
            length: 1,
            ..plan()
        };
        let mut heads = [head(12.), head(48.)];
        layout(&mut tabs, &mut heads, &[1], &[], p).unwrap();
        assert_eq!(tabs.map(|t| t.x), [52., 96., 232.]);
        assert_eq!(heads[0].x, 216.);
        let pinned = Plan { pinned: true, ..p };
        layout(&mut tabs, &mut heads, &[1], &[], pinned).unwrap();
        assert_eq!(tabs.map(|t| t.x), [0., 36., 148.]);
        assert!(heads.iter().all(|h| !h.placed));
    }

    #[test]
    fn no_divider_at_end_or_without_kept_tabs() {
        let mut heads = [head(12.), head(60.)];
        let empty = [Empty {
            slot: 1,
            width: 60.,
        }];
        layout(
            &mut [Tab {
                kept: true,
                ..tab()
            }],
            &mut heads,
            &[],
            &empty,
            plan(),
        )
        .unwrap();
        assert!(!heads[0].placed && heads[1].placed);
        assert_eq!(heads[1].x, 94.);
        layout(&mut [tab()], &mut heads, &[], &[], plan()).unwrap();
        assert!(heads.iter().all(|h| !h.placed));
        assert!(layout(
            &mut [Tab {
                start: usize::MAX,
                length: 2,
                ..tab()
            }],
            &mut heads,
            &[],
            &[],
            plan()
        )
        .is_none());
    }

    #[test]
    fn arriving_row_groups_folded_and_open_heads_with_divider_and_more() {
        let tabs = [
            Tab { pin: true, ..tab() },
            Tab {
                kept: true,
                shown: false,
                length: 2,
                ..tab()
            },
            Tab {
                start: 2,
                length: 1,
                more: true,
                ..tab()
            },
        ];
        let mut output = [Item::default(); 7];
        assert_eq!(items(&tabs, 3, &mut output), Some(7));
        assert_eq!(
            output.map(|i| (i.slot, i.kind)),
            [(0, 0), (0, 1), (1, 1), (2, 3), (2, 1), (2, 0), (2, 2)]
        );
        assert!(items(&tabs, 3, &mut output[..6]).is_none());
        assert!(items(&tabs, 2, &mut output).is_none());
    }

    #[test]
    fn drag_interpolates_missing_slots_and_uses_first_split_member() {
        let point = |key, value, folder| Point { key, value, folder };
        let mut data = [
            point(3, 90., true),
            point(1, 10., false),
            point(3, 120., false),
            point(1, 34., false),
        ];
        let count = points(&mut data);
        assert_eq!(count, 2);
        let row = &data[..count];
        assert_eq!(slot(row, -10., 40.), 0.5);
        assert_eq!(slot(row, 50., 40.), 2.);
        assert_eq!(slot(row, 110., 40.), 3.5);
        assert_eq!(slot(&[], 50., 40.), 0.);
    }
}
