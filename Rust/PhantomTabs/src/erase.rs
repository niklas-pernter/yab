//! VT erasure and rectangular operations. Pages remain under the terminal
//! lock. The host applies image, bidi, wrap and damage metadata after edits.
use super::cells::{seam, Cells};
use super::grid::BLANK;
use super::motion::Screen;
use super::{read, write};

const PROTECTED: u64 = 1 << 44;

#[repr(C)]
#[derive(Default, Debug)]
pub struct Erased {
    start: usize,
    end: usize,
    changes: usize,
    edge: bool,
    wrap: bool,
    mode: bool,
    following: bool,
    refresh: bool,
}

fn erase(row: &mut [u64], start: usize, end: usize, selective: bool, fill: u64) -> Erased {
    let mut edit = Erased::default();
    let end = end.min(row.len());
    let mut i = start.min(end);
    if !selective {
        // A plain erase counts as one mutation, even at the pending-wrap
        // column. Each severed double-width character also changes the row.
        edit.start = i;
        edit.end = end;
        edit.changes = 1 + seam(row, i) as usize + seam(row, end) as usize;
        row[i..end].fill(fill);
        return edit;
    }
    while i < end {
        if row[i] & PROTECTED != 0 {
            i += 1;
            continue;
        }
        let first = i;
        while i < end && row[i] & PROTECTED == 0 {
            i += 1;
        }
        if edit.changes == 0 {
            edit.start = first;
        }
        edit.end = i;
        edit.changes += 1 + seam(row, first) as usize + seam(row, i) as usize;
        row[first..i].fill(fill);
    }
    edit
}

/// # Safety
/// Borrow a live writable page. EL and ECH edit the cursor row in one call.
#[no_mangle]
pub unsafe extern "C" fn phantom_erase_line(
    page: Cells,
    cols: usize,
    x: usize,
    command: u8,
    parameter: isize,
    iso: bool,
    dec: bool,
    fill: u64,
) -> Erased {
    let selective = iso || (command == b'K' && dec);
    let x = x.min(cols);
    let (start, end) = match (command, parameter) {
        (b'K', 0) => (x, cols),
        (b'K', 1) => (0, x.saturating_add(1)),
        (b'K', 2) => (0, cols),
        (b'X', n) => (x, x.saturating_add(n.max(1) as usize)),
        _ => {
            return Erased {
                refresh: command == b'K' && !selective,
                ..Erased::default()
            }
        }
    };
    let row = unsafe { write(page.base, page.count) };
    let mut edit = erase(row, start, end.min(cols), selective, fill);
    edit.edge = command == b'X' || (edit.changes != 0 && edit.end >= cols);
    edit.refresh = command == b'K' || selective;
    edit
}

#[repr(C)]
pub struct EraseRow {
    page: Cells,
    edit: Erased,
}

#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct Display {
    first: usize,
    end: usize,
    x: usize,
    y: usize,
    cols: usize,
    trim: usize,
    base: usize,
    shown: usize,
    mode: u8,
    selective: bool,
    reverse: bool,
    detach: bool,
}

#[no_mangle]
pub extern "C" fn phantom_erase_plan(
    screen: Screen,
    parameter: isize,
    iso: bool,
    dec: bool,
    lines: usize,
    base: usize,
    shown: usize,
) -> Display {
    let mut plan = Display::default();
    if screen.cols <= 0 || screen.rows <= 0 {
        return plan;
    }
    let rows = screen.rows as usize;
    if parameter == 3 {
        plan.trim = lines.saturating_sub(rows);
        plan.base = base.saturating_sub(plan.trim);
        plan.shown = shown.saturating_sub(plan.trim);
        return plan;
    }
    if !matches!(parameter, 0..=2) || base > lines || rows > lines - base {
        return plan;
    }
    plan.cols = screen.cols as usize;
    plan.x = screen.x.clamp(0, screen.cols) as usize;
    plan.y = screen.y.clamp(0, screen.rows - 1) as usize;
    plan.mode = parameter as u8;
    plan.first = if parameter == 0 { plan.y } else { 0 };
    plan.end = if parameter == 1 { plan.y + 1 } else { rows };
    plan.selective = iso || dec;
    plan.reverse = !plan.selective && parameter != 0;
    plan.detach = parameter == 1 && plan.y + 1 < rows && plan.x + 1 >= plan.cols;
    plan
}

impl Display {
    fn edit(self, row: &mut [u64], y: usize, fill: u64) -> Erased {
        let cursor = self.y == y && self.mode != 2;
        let start = if cursor && self.mode == 0 { self.x } else { 0 };
        let end = if cursor && self.mode == 1 {
            self.x.saturating_add(1).min(self.cols)
        } else {
            self.cols
        };
        let mut edit = erase(row, start, end, self.selective, fill);
        edit.edge = edit.changes != 0 && edit.end >= self.cols;
        edit.wrap = !self.selective && start == 0;
        edit.mode = !self.selective && !cursor;
        edit.following = !self.selective && cursor && self.detach;
        edit
    }
}

/// # Safety
/// Lend a disjoint row descriptor buffer and exclusive cell pages for
/// this contiguous part of the display. Rows are addressed in screen order.
#[no_mangle]
pub unsafe extern "C" fn phantom_erase_rows(
    plan: Display,
    rows: *mut EraseRow,
    count: usize,
    first: usize,
    fill: u64,
) -> bool {
    if first < plan.first || first > plan.end || count > plan.end - first {
        return false;
    }
    for (i, entry) in unsafe { write(rows, count) }.iter_mut().enumerate() {
        entry.edit = plan.edit(
            unsafe { write(entry.page.base, entry.page.count) },
            first + i,
            fill,
        );
    }
    true
}

#[repr(C)]
#[derive(Default, Debug)]
pub struct Rectangle {
    top: usize,
    left: usize,
    height: usize,
    width: usize,
    target_y: usize,
    target_x: usize,
    reverse: bool,
}

// Requests are one-based and inclusive. In origin mode the coordinates
// are relative to the scroll region but still clipped to the full page.
#[no_mangle]
pub extern "C" fn phantom_rectangle(
    screen: Screen,
    top: isize,
    left: isize,
    bottom: isize,
    right: isize,
) -> Rectangle {
    let mut area = Rectangle::default();
    if screen.rows <= 0 || screen.cols <= 0 {
        return area;
    }
    let axis = |first: isize, last: isize, size: isize, margin: isize| {
        let first = first.max(1);
        let last = if last < 0 { size } else { last.min(size) };
        if first > last {
            return None;
        }
        let offset = if screen.origin { margin.max(0) } else { 0 };
        let start = (first - 1).saturating_add(offset).min(size - 1);
        let end = last.saturating_add(offset).min(size);
        Some((start as usize, (end - start) as usize))
    };
    if let (Some((y, h)), Some((x, w))) = (
        axis(top, bottom, screen.rows, screen.top),
        axis(left, right, screen.cols, screen.left),
    ) {
        area.top = y;
        area.height = h;
        area.left = x;
        area.width = w;
    }
    area
}

/// # Safety
/// Lend the active CSI parameter slice. The backing page stays with Swift.
#[no_mangle]
pub unsafe extern "C" fn phantom_rectangle_copy(
    screen: Screen,
    parameters: *const isize,
    count: usize,
) -> Rectangle {
    let params = unsafe { read(parameters, count) };
    if screen.rows <= 0 || screen.cols <= 0 {
        return Rectangle::default();
    }
    // Match the pinned parser's trailing parameter convention for DECCRA.
    let arg = |i: usize, default: isize| {
        if count > i + 1 && params[i] != 0 {
            params[i]
        } else {
            default
        }
    };
    if arg(4, 1) != 1 || arg(7, 1) != 1 {
        return Rectangle::default();
    }
    let mut area = phantom_rectangle(
        screen,
        arg(0, 1),
        arg(1, 1),
        arg(2, screen.rows - 1),
        arg(3, screen.cols - 1),
    );
    let target = |value: isize, margin: isize, size: isize| {
        let offset = if screen.origin { margin.max(0) } else { 0 };
        (value.max(1) - 1).saturating_add(offset).min(size - 1) as usize
    };
    area.target_y = target(arg(5, 1), screen.top, screen.rows);
    area.target_x = target(arg(6, 1), screen.left, screen.cols);
    area.width = area.width.min(screen.cols as usize - area.target_x);
    area.height = area.height.min(screen.rows as usize - area.target_y);
    // A per-row memmove handles horizontal overlap. Copy bottom-up for
    // downward overlap so no source row needs a temporary snapshot.
    area.reverse = area.target_y > area.top && area.target_y < area.top + area.height;
    area
}

/// # Safety
/// Borrow a live writable row. DECSERA preserves attributes and payloads,
/// and ignores ISO protection. Background-only cells need a native style ID.
#[no_mangle]
pub unsafe extern "C" fn phantom_rectangle_clear(
    page: Cells,
    left: usize,
    width: usize,
    iso: bool,
) -> Erased {
    if !page.contains(left, width) {
        return Erased::default();
    }
    let cells = &mut unsafe { write(page.base, page.count) }[left..left + width];
    if cells
        .iter()
        .any(|cell| cell & 2 != 0 && (iso || cell & PROTECTED == 0))
    {
        return Erased {
            changes: usize::MAX,
            ..Erased::default()
        };
    }
    let mut edit = Erased::default();
    for (i, cell) in cells.iter_mut().enumerate() {
        if !iso && *cell & PROTECTED != 0 {
            continue;
        }
        *cell = (*cell & BLANK) | (32 << 2);
        if edit.changes == 0 {
            edit.start = left + i;
        }
        edit.end = left + i + 1;
        edit.changes += 1;
    }
    edit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::{TAIL, WIDE};

    fn screen() -> Screen {
        Screen {
            x: 5,
            y: 4,
            cols: 6,
            rows: 7,
            left: 2,
            right: 4,
            top: 1,
            bottom: 5,
            margins: true,
            origin: false,
        }
    }

    fn page(row: &mut [u64]) -> Cells {
        Cells {
            base: row.as_mut_ptr(),
            count: row.len(),
        }
    }

    #[test]
    fn erase_repairs_cut_pairs_and_skips_protected_islands() {
        let mut row = [WIDE | 8, TAIL, PROTECTED | 12, 20, 24, PROTECTED | 4];
        let edit = erase(&mut row, 1, 100, true, 16);
        assert_eq!((edit.start, edit.end, edit.changes), (1, 5, 3));
        assert_eq!(row, [0, 16, PROTECTED | 12, 16, 16, PROTECTED | 4]);
        assert_eq!(erase(&mut row, 2, 3, true, 0).changes, 0);
    }

    #[test]
    fn ech_respects_iso_and_always_breaks_the_edge_even_for_protected_text() {
        let mut row = [PROTECTED | 12, PROTECTED | 12, 20, 24, WIDE | 8, TAIL];
        let edit = unsafe { phantom_erase_line(page(&mut row), 6, 0, b'X', 0, true, false, 4) };
        assert!(edit.edge && edit.refresh && edit.changes == 0);
        let edit = unsafe { phantom_erase_line(page(&mut row), 6, 1, b'X', 4, false, true, 4) };
        assert_eq!(row, [PROTECTED | 12, 4, 4, 4, 4, 0]);
        assert_eq!(edit.changes, 2);
        assert!(edit.edge && !edit.refresh);
        let edit = unsafe { phantom_erase_line(page(&mut row), 6, 6, b'K', 0, false, false, 8) };
        assert!(edit.edge && edit.refresh);
        assert_eq!((edit.start, edit.end), (6, 6));
        assert_eq!(row, [PROTECTED | 12, 4, 4, 4, 4, 0]);
    }

    #[test]
    fn display_clips_scroll_history_and_keeps_a_scrolled_viewer() {
        let trim = phantom_erase_plan(screen(), 3, true, true, 17, 10, 2);
        assert_eq!((trim.trim, trim.base, trim.shown, trim.end), (10, 0, 0, 0));
        let short = phantom_erase_plan(screen(), 0, false, false, 7, 1, 1);
        assert_eq!(short.end, 0);
        let below = phantom_erase_plan(screen(), 0, false, false, 8, 1, 0);
        assert_eq!((below.first, below.end), (4, 7));
        let mut cursor = [4; 6];
        let edit = below.edit(&mut cursor, 4, 0);
        assert_eq!(cursor, [4, 4, 4, 4, 4, 0]);
        assert!(edit.edge && !edit.wrap && !edit.mode);
        let full = below.edit(&mut cursor, 5, 0);
        assert!(full.edge && full.wrap && full.mode);
    }

    #[test]
    fn only_plain_erase_above_detaches_the_following_wrap() {
        let mut row = [4, 4, 4, 4, 4, PROTECTED];
        let plan = phantom_erase_plan(screen(), 1, false, true, 7, 0, 0);
        let partial = plan.edit(&mut row, 4, 0);
        assert!(!partial.following && !partial.wrap && !partial.edge && !partial.mode);
        assert_eq!(row[5], PROTECTED);
        let plan = phantom_erase_plan(screen(), 1, false, false, 7, 0, 0);
        let full = plan.edit(&mut row, 4, 0);
        assert!(full.following && full.wrap && full.edge && !full.mode);
        assert!(plan.reverse);
        assert_eq!(row, [0; 6]);
    }

    #[test]
    fn rectangle_copy_orders_overlap_and_clips_origin_coordinates() {
        let mut s = screen();
        let params = [1, 1, 5, 5, 1, 2, 3, 1];
        let area = unsafe { phantom_rectangle_copy(s, params.as_ptr(), params.len()) };
        assert_eq!(
            (area.target_y, area.target_x, area.width, area.height),
            (1, 2, 4, 5)
        );
        assert!(area.reverse);
        s.origin = true;
        let area = unsafe { phantom_rectangle_copy(s, params.as_ptr(), params.len()) };
        assert_eq!((area.left, area.top, area.width, area.height), (2, 1, 2, 5));
        assert_eq!((area.target_x, area.target_y), (4, 2));
        assert_eq!(phantom_rectangle(s, 4, 1, 2, 5).height, 0);
        assert_eq!(phantom_rectangle(s, 1, 1, isize::MAX, isize::MAX).width, 4);
    }

    #[test]
    fn selective_rectangle_keeps_style_payload_and_falls_back_before_any_write() {
        let style = 23 << 26 | 12 << 48;
        let mut row = [style | WIDE | 65 << 2, style | TAIL, PROTECTED | 66 << 2, 2];
        let before = row;
        let retry = unsafe { phantom_rectangle_clear(page(&mut row), 0, 4, false) };
        assert_eq!(retry.changes, usize::MAX);
        assert_eq!(before, row);
        let edit = unsafe { phantom_rectangle_clear(page(&mut row), 0, 3, false) };
        assert_eq!((edit.start, edit.end, edit.changes), (0, 2, 2));
        assert_eq!(row, [style | 128, style | 128, before[2], 2]);
        let edit = unsafe { phantom_rectangle_clear(page(&mut row), 2, 1, true) };
        assert_eq!((edit.changes, row[2]), (1, PROTECTED | 128));
    }
}
