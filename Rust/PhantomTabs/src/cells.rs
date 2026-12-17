//! Packed terminal rows. The Swift page owns exactly one handle and can
//! borrow its stable storage until the page is released. Resize makes a new
//! page so a snapshot or a reflow can never observe a relocated buffer.
use super::arena::Arena;
use super::grid::{BLANK, CONTENT, TAIL, WIDE, WIDTH};
use super::{read, write};
use std::ptr;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Cells {
    pub(super) base: *mut u64,
    pub(super) count: usize,
}

impl Cells {
    pub(super) fn contains(self, start: usize, n: usize) -> bool {
        start <= self.count && n <= self.count - start
    }
}

/// # Safety
/// Pass a live source page or a zeroed handle. Width must fit an allocation.
#[no_mangle]
pub unsafe extern "C" fn phantom_cells_new(source: Cells, width: usize, fill: u64) -> Cells {
    let mut cells = Vec::with_capacity(width);
    cells.extend_from_slice(unsafe { read(source.base, source.count.min(width)) });
    cells.resize(width, fill);
    Cells {
        base: Box::into_raw(cells.into_boxed_slice()).cast(),
        count: width,
    }
}

/// # Safety
/// Release the exact pair returned by new, once, after all borrows end.
#[no_mangle]
pub unsafe extern "C" fn phantom_cells_free(page: Cells) {
    if !page.base.is_null() {
        drop(unsafe { Box::from_raw(ptr::slice_from_raw_parts_mut(page.base, page.count)) });
    }
}

/// # Safety
/// Lend an exclusive page for the call.
#[no_mangle]
pub unsafe extern "C" fn phantom_cells_fill(
    page: Cells,
    start: usize,
    n: usize,
    fill: u64,
) -> bool {
    if !page.contains(start, n) {
        return false;
    }
    (unsafe { write(page.base, page.count) })[start..start + n].fill(fill);
    true
}

/// # Safety
/// Pass live pages using compatible identifiers, with exclusive destination
/// access. A page may be both source and destination, even for overlap.
#[no_mangle]
pub unsafe extern "C" fn phantom_cells_copy(
    dst: Cells,
    to: usize,
    src: Cells,
    from: usize,
    n: usize,
) -> bool {
    if !src.contains(from, n) || !dst.contains(to, n) {
        return false;
    }
    if n > 0 {
        unsafe { ptr::copy(src.base.add(from), dst.base.add(to), n) };
    }
    true
}

pub(super) fn has_text(cell: u64, arena: &Arena) -> bool {
    match cell & 3 {
        0 => cell & CONTENT != 0,
        1 => arena
            .get(((cell & CONTENT) >> 2) as u32)
            .is_some_and(|values| values[0] != 0),
        _ => false,
    }
}

/// # Safety
/// Lend a live page and its arena.
#[no_mangle]
pub unsafe extern "C" fn phantom_cells_any(page: Cells, arena: &Arena) -> bool {
    const STYLE: u64 = 0xffff << 26;
    // Background-only cells have a color even with no text or style ID.
    unsafe { read(page.base, page.count) }
        .iter()
        .any(|&c| c & (STYLE | 2) != 0 || has_text(c, arena))
}

// Keep protection, hyperlink and semantic metadata on demoted halves.
pub(super) fn seam(row: &mut [u64], x: usize) -> bool {
    if x == 0 || x > row.len() || row[x - 1] & WIDTH != WIDE {
        return false;
    }
    row[x - 1] &= BLANK;
    if x < row.len() && row[x] & WIDTH == TAIL {
        row[x] &= BLANK;
    }
    true
}

/// # Safety
/// Lend an exclusive page for the call.
#[no_mangle]
pub unsafe extern "C" fn phantom_cells_seam(page: Cells, x: usize) -> bool {
    seam(unsafe { write(page.base, page.count) }, x)
}

/// # Safety
/// Lend an exclusive page. The margin is inclusive. Return the number of
/// additional generation changes from repairing split wide characters.
#[no_mangle]
pub unsafe extern "C" fn phantom_cells_shift(
    page: Cells,
    pos: usize,
    n: usize,
    margin: usize,
    fill: u64,
    insert: bool,
) -> isize {
    if margin >= page.count || pos > margin {
        return -1;
    }
    let row = unsafe { write(page.base, page.count) };
    let end = margin + 1;
    let take = n.min(end - pos);
    let mut repairs = seam(row, pos) as isize;
    if insert {
        repairs += seam(row, end) as isize;
        if take < end - pos {
            repairs += seam(row, end - take) as isize;
        }
        row.copy_within(pos..end - take, pos + take);
        row[pos..pos + take].fill(fill);
    } else {
        repairs += seam(row, pos.saturating_add(n)) as isize;
        repairs += seam(row, end) as isize;
        row.copy_within(pos + take..end, pos);
        row[end - take..end].fill(fill);
    }
    repairs
}

/// # Safety
/// Lend two live, readable pages whose arenas use the same identifiers.
#[no_mangle]
pub unsafe extern "C" fn phantom_same_row(a: Cells, b: Cells) -> bool {
    a.count == b.count && unsafe { read(a.base, a.count) == read(b.base, b.count) }
}

#[repr(C)]
#[derive(Default, Debug, PartialEq)]
pub struct RowFeatures {
    clusters: usize,
    blink: bool,
}

/// # Safety
/// Borrow a readable row and arena, with exclusive output for cols indices.
/// Snapshot copies only change on a new row identity or content generation.
#[no_mangle]
pub unsafe extern "C" fn phantom_row_features(
    page: Cells,
    arena: &Arena,
    cols: usize,
    columns: *mut usize,
) -> RowFeatures {
    let mut result = RowFeatures::default();
    let limit = cols.min(page.count);
    let row = unsafe { read(page.base, limit) };
    let output = unsafe { write(columns, limit) };
    let mut skip = false;
    for (i, &cell) in row.iter().enumerate() {
        // Palette and RGB background cells encode their own attributes.
        if !result.blink && cell & 2 == 0 {
            result.blink = arena.blinks((cell >> 26) as u16);
        }
        if skip {
            skip = false;
            continue;
        }
        if cell & 3 == 1 {
            output[result.clusters] = i;
            result.clusters += 1;
        }
        skip = cell & WIDTH == WIDE;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_rows_find_blink_and_cluster_heads_without_scanning_padding() {
        let mut arena = Arena::new(3, 0);
        let key = (crate::rendition::BLINK as u64) << 52;
        let style = (crate::arena::phantom_arena_style(&mut arena, key, 0) as u64) << 26;
        let mut row = [style | 2, WIDE | 1, TAIL, 1, style];
        let page = Cells {
            base: row.as_mut_ptr(),
            count: row.len(),
        };
        let mut columns = [0usize; 5];
        let summary = unsafe { phantom_row_features(page, &arena, 4, columns.as_mut_ptr()) };
        assert_eq!(
            summary,
            RowFeatures {
                clusters: 2,
                blink: false
            }
        );
        assert_eq!(columns[..2], [1, 3]);
        let full = unsafe { phantom_row_features(page, &arena, 5, columns.as_mut_ptr()) };
        assert!(full.blink);
        assert_eq!(full.clusters, 2);
    }

    #[test]
    fn page_growth_copy_overlap_and_bounds() {
        unsafe {
            let empty = phantom_cells_new(Cells::default(), 0, 0);
            let page = phantom_cells_new(empty, 5, 9);
            assert!(phantom_cells_fill(page, 1, 2, 5));
            assert!(phantom_cells_copy(page, 1, page, 0, 4));
            assert_eq!(read(page.base, 5), [9, 9, 5, 5, 9]);
            assert!(phantom_cells_copy(page, 0, page, 1, 4));
            assert!(!phantom_cells_copy(page, 3, page, 0, 3));
            assert!(!phantom_cells_fill(page, 2, usize::MAX, 0));
            let small = phantom_cells_new(page, 3, 0);
            phantom_cells_free(page);
            let large = phantom_cells_new(small, 5, 7);
            phantom_cells_free(small);
            assert_eq!(read(large.base, 5), [9, 5, 5, 7, 7]);
            phantom_cells_free(large);
            phantom_cells_free(empty);
        }
    }

    #[test]
    fn shifts_repair_cut_pairs_and_keep_metadata_outside_margins() {
        let style = (1 << 44) | (12 << 45) | (1 << 62);
        let head = WIDE | (0x4e00 << 2) | style;
        let tail = TAIL | style;
        let mut row = [head, tail, 4, head, tail, head, tail, 8];
        let page = Cells {
            base: row.as_mut_ptr(),
            count: row.len(),
        };
        unsafe {
            assert_eq!(phantom_cells_shift(page, 1, 2, 5, 12, true), 3);
            assert_eq!(row, [style, 12, 12, style, 4, style, style, 8]);
            row.copy_from_slice(&[head, tail, head, tail, 4, head, tail, 8]);
            assert_eq!(phantom_cells_shift(page, 1, 2, 5, 12, false), 3);
            assert_eq!(row, [style, style, 4, style, 12, 12, style, 8]);
            assert_eq!(phantom_cells_shift(page, 1, usize::MAX, 2, 16, false), 0);
            assert_eq!(phantom_cells_shift(page, 1, 4, usize::MAX, 0, true), -1);
            assert_eq!(row, [style, 16, 16, style, 12, 12, style, 8]);
        }
    }
}
