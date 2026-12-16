//! Decode a packed row without constructing a string and a style per cell.
//! Painting borrows a frame snapshot. Text export borrows the terminal's
//! locked buffer. No cell or arena reference survives either operation.
use super::arena::Arena;
use super::cells::{has_text, Cells};
use super::grid::{phantom_text_end, CONTENT, WIDE, WIDTH};
use super::{read, write};
use std::mem::MaybeUninit;

const STYLE: u64 = 0xffff << 26;
const LINK: u64 = 0xffff << 45;

fn plain(cell: u64) -> Option<(u64, u8)> {
    if cell & WIDTH != 0 {
        return None;
    }
    let (key, byte) = match cell & 3 {
        0 => {
            let code = (cell & CONTENT) >> 2;
            match code {
                0 => (cell & STYLE, b' '),
                0x20..=0x7e => (cell & STYLE, code as u8),
                _ => return None,
            }
        }
        1 => return None,
        // A palette or RGB background carries its own attribute key.
        _ => (cell & (CONTENT | 3), b' '),
    };
    // Only the presence of a payload affects link decoration. Hover,
    // selection and search boundaries are supplied by the frame.
    Some((key | (u64::from(cell & LINK != 0) << 45), byte))
}

fn spans(row: &[u64], edges: &[usize], bytes: &mut [u8], lengths: &mut [usize]) -> bool {
    lengths.fill(0);
    for &edge in edges {
        if let Some(slot) = lengths.get_mut(edge) {
            *slot = usize::MAX;
        }
    }
    let mut complete = true;
    let mut last = None;
    let mut start = 0;
    for (i, &cell) in row.iter().enumerate() {
        let boundary = lengths[i] != 0;
        lengths[i] = 0;
        let Some((key, byte)) = plain(cell) else {
            // The host still shapes clusters, wide characters, graphics
            // and fallback glyphs. Resume batching after the complex cell.
            last = None;
            complete = false;
            continue;
        };
        if boundary || last != Some(key) {
            start = i;
            last = Some(key);
        }
        bytes[i] = byte;
        lengths[start] = i - start + 1;
    }
    complete
}

/// # Safety
/// Borrow a live page and edge_count readable indices. Both exclusive
/// output arrays must have cols initialized elements and not alias inputs.
#[no_mangle]
pub unsafe extern "C" fn phantom_paint_spans(
    page: Cells,
    cols: usize,
    edges: *const usize,
    edge_count: usize,
    bytes: *mut u8,
    lengths: *mut usize,
) -> bool {
    if cols > page.count {
        return false;
    }
    unsafe {
        spans(
            read(page.base, cols),
            read(edges, edge_count),
            write(bytes, cols),
            write(lengths, cols),
        )
    }
}

struct Text<'a> {
    out: &'a mut [MaybeUninit<u8>],
    needed: usize,
    spaces: bool,
}

impl Text<'_> {
    fn scalar(&mut self, code: u32) {
        if code <= 0x7f {
            if let Some(byte) = self.out.get_mut(self.needed) {
                byte.write(if self.spaces && code == 0 {
                    b' '
                } else {
                    code as u8
                });
            }
            self.needed = self.needed.saturating_add(1);
            return;
        }
        let mut bytes = [0; 4];
        let text = char::from_u32(code).unwrap_or(' ').encode_utf8(&mut bytes);
        let end = self.needed.saturating_add(text.len());
        if let Some(dst) = self.out.get_mut(self.needed..end) {
            for (slot, &byte) in dst.iter_mut().zip(text.as_bytes()) {
                slot.write(byte);
            }
        }
        self.needed = end;
    }

    fn cell(&mut self, cell: u64, arena: &Arena) {
        let code = ((cell & CONTENT) >> 2) as u32;
        match cell & 3 {
            0 => self.scalar(code),
            1 => {
                for &value in arena.get(code).unwrap_or(&[32]) {
                    self.scalar(value);
                }
            }
            _ => self.scalar(0),
        }
    }
}

/// # Safety
/// The page must use the borrowed arena's identifiers. The output must
/// hold capacity writable bytes disjoint from both inputs. Only consume
/// it when the returned length fits.
#[no_mangle]
pub unsafe extern "C" fn phantom_row_utf8(
    page: Cells,
    arena: &Arena,
    start: usize,
    end: usize,
    trim: bool,
    skip_wide: bool,
    spaces: bool,
    out: *mut u8,
    capacity: usize,
) -> usize {
    let mut end = end.min(page.count);
    if trim {
        end = end.min(unsafe { phantom_text_end(page.base, page.count, arena) });
    }
    if start >= end {
        return 0;
    }
    let row = unsafe { read(page.base, end) };
    let mut text = Text {
        out: unsafe { write(out.cast::<MaybeUninit<u8>>(), capacity) },
        needed: 0,
        spaces,
    };
    for i in start..end {
        if skip_wide && i > 0 && row[i - 1] & WIDTH == WIDE && !has_text(row[i], arena) {
            continue;
        }
        text.cell(row[i], arena);
    }
    text.needed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::TAIL;

    fn cell(c: char) -> u64 {
        u64::from(c) << 2
    }

    #[test]
    fn spans_keep_backgrounds_links_and_markup_boundaries() {
        let a = cell('a');
        let rgb = 3 | 0xabcd << 2;
        let values = [
            a,
            a,
            0,
            0,
            a | STYLE,
            a | STYLE,
            a | STYLE,
            a | 1 << 45,
            a | 2 << 45,
            a,
            rgb,
            rgb,
            2 | 0xabcd << 2,
        ];
        let mut bytes = [0; 13];
        let mut lengths = [0; 13];
        assert!(spans(
            &values,
            &[2, 5, 0, 5, 7, 13, usize::MAX],
            &mut bytes,
            &mut lengths
        ));
        assert_eq!(bytes, *b"aa  aaaaaa   ");
        assert_eq!(lengths, [2, 0, 2, 0, 1, 2, 0, 2, 0, 1, 2, 0, 1]);
    }

    #[test]
    fn mixed_rows_resume_after_native_glyphs_without_consuming_their_columns() {
        let a = cell('a');
        let values = [
            a,
            a,
            1 | 4,
            cell('界') | WIDE,
            TAIL,
            a,
            a,
            cell('│'),
            0,
            0,
            cell('\t'),
        ];
        let mut bytes = [0; 11];
        let mut lengths = [0; 11];
        assert!(!spans(&values, &[2, 3, 4], &mut bytes, &mut lengths));
        assert_eq!(lengths, [2, 0, 0, 0, 0, 2, 0, 0, 2, 0, 0]);
        assert_eq!(&bytes[5..7], b"aa");
        assert_eq!(&bytes[8..10], b"  ");
    }

    fn decode(
        row: &mut [u64],
        arena: &Arena,
        range: std::ops::Range<usize>,
        trim: bool,
        skip: bool,
        spaces: bool,
    ) -> String {
        let page = Cells {
            base: row.as_mut_ptr(),
            count: row.len(),
        };
        let encode = |out: &mut [u8]| unsafe {
            phantom_row_utf8(
                page,
                arena,
                range.start,
                range.end,
                trim,
                skip,
                spaces,
                out.as_mut_ptr(),
                out.len(),
            )
        };
        let n = encode(&mut []);
        let mut out = vec![0; n + 3];
        for limit in 0..=n {
            out.fill(0xf1);
            assert_eq!(encode(&mut out[..limit]), n);
            assert!(out[limit..].iter().all(|&b| b == 0xf1));
        }
        String::from_utf8(out[..n].to_vec()).unwrap()
    }

    #[test]
    fn utf8_ranges_preserve_wide_edges_combining_sequences_and_nuls() {
        let mut arena = Arena::new(0, 3);
        let emoji = arena.intern(&[0x1f469, 0x200d, 0x1f4bb]);
        let mark = arena.intern(&[101, 0x301]);
        let mut row = [
            cell('界') | WIDE,
            TAIL,
            cell('x'),
            0,
            1 | (mark as u64) << 2,
            1 | (emoji as u64) << 2 | WIDE,
            TAIL,
            2,
            3,
        ];
        assert_eq!(
            decode(&mut row, &arena, 0..9, true, true, true),
            "界x e\u{301}👩‍💻"
        );
        assert_eq!(decode(&mut row, &arena, 1..3, true, true, false), "x");
        assert_eq!(
            decode(&mut row, &arena, 3..8, false, true, false),
            "\0e\u{301}👩‍💻\0"
        );
        assert_eq!(decode(&mut row, &arena, 5..9, true, false, false), "👩‍💻\0");
        assert_eq!(
            decode(&mut row, &arena, 6..usize::MAX, false, true, true),
            "  "
        );
        assert_eq!(decode(&mut row, &arena, 10..11, false, true, true), "");
    }

    #[test]
    fn content_after_a_wide_head_is_never_dropped() {
        let arena = Arena::new(0, 0);
        let mut row = [cell('x') | WIDE, cell('!'), cell('界') | WIDE];
        assert_eq!(decode(&mut row, &arena, 0..3, true, true, false), "x!界");
    }
}
