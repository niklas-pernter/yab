//! The bulk print and scrollback paths use SwiftTerm's packed 64-bit cells.
//! All identifiers belong to the caller's cell arena. Only the immutable
//! Unicode properties are shared between terminals.
use super::{read, write};
use std::{mem::MaybeUninit, sync::OnceLock};

pub(super) const CONTENT: u64 = 0xff_ffff << 2;
pub(super) const WIDTH: u64 = 3 << 42;
pub(super) const WIDE: u64 = 1 << 42;
pub(super) const TAIL: u64 = 2 << 42;
pub(super) const BLANK: u64 = !(3 | CONTENT | WIDTH);
const PAGES: usize = 0x1100;

struct Unicode {
    width_index: Box<[u8]>,
    widths: Box<[u8]>,
    break_index: Box<[u8]>,
    breaks: Box<[u8]>,
}

static TABLES: OnceLock<Unicode> = OnceLock::new();

impl Unicode {
    fn new(wi: &[u8], widths: &[u8], bi: &[u8], breaks: &[u8]) -> Option<Self> {
        if wi.len() != PAGES
            || bi.len() != PAGES
            || wi.iter().any(|&p| p as usize >= widths.len() / 64)
            || bi.iter().any(|&p| p as usize >= breaks.len() / 256)
        {
            return None;
        }
        Some(Self {
            width_index: wi.into(),
            widths: widths.into(),
            break_index: bi.into(),
            breaks: breaks.into(),
        })
    }

    // Each page represents 256 Unicode scalars. Widths use two bits,
    // encoding -1, 0, 1 or 2 columns as 0, 1, 2 or 3.
    #[inline]
    fn width(&self, value: u32) -> u8 {
        let i = value as usize;
        let page = self.width_index[i >> 8] as usize;
        let packed = self.widths[page * 64 + (i & 255) / 4];
        ((packed >> (2 * (i & 3))) & 3).saturating_sub(1)
    }

    #[inline]
    fn properties(&self, value: u32) -> u8 {
        let i = value as usize;
        let page = self.break_index[i >> 8] as usize;
        if page == 0 {
            0
        } else {
            self.breaks[page * 256 + (i & 255)]
        }
    }
}

/// # Safety
/// Lend the four immutable byte slices of the indicated lengths. Call once
/// with the application's pinned SwiftTerm data before decoding runs.
#[no_mangle]
pub unsafe extern "C" fn phantom_unicode(
    wi: *const u8,
    ni: usize,
    widths: *const u8,
    nw: usize,
    bi: *const u8,
    nb: usize,
    breaks: *const u8,
    np: usize,
) -> bool {
    let Some(tables) = Unicode::new(
        read(wi, ni),
        read(widths, nw),
        read(bi, nb),
        read(breaks, np),
    ) else {
        return false;
    };
    TABLES.get_or_init(|| tables);
    true
}

// Only accept boundaries that UnicodeUtil.graphemeJoinNonEmojiModifier
// classifies as a definite break. Leave both joins and ambiguous clusters
// for the host's grapheme arena, including Indic conjuncts and emoji ZWJ.
#[inline]
fn separate(previous: u32, prev: u8, next: u8) -> bool {
    if previous == 0 || prev | next == 0 {
        return true;
    }
    let left = prev & 7;
    let right = next & 7;
    if left == 6 || right == 6 {
        return true;
    } // control
    if next & 0x30 != 0 || prev & 8 != 0 {
        return false;
    } // Extend, SpacingMark, Prepend
    if right != 0 {
        const HANGUL_JOINS: u64 = 0x0000_080c_080c_3600;
        return HANGUL_JOINS & (1 << (left * 8 + right)) == 0;
    }
    previous != 0x200d && !(next & 0xc0 == 0x40 && prev & 0x80 != 0)
}

// Decode one well-formed scalar. Incomplete and malformed bytes remain
// untouched for the streaming parser, which owns replacement and putback.
#[inline]
fn scalar(bytes: &[u8]) -> Option<(u32, usize)> {
    let a = *bytes.first()?;
    let (mut value, n, min) = match a {
        0..=0x7f => return Some((a as u32, 1)),
        0xc2..=0xdf => (u32::from(a & 31), 2, 0x80),
        0xe0..=0xef => (u32::from(a & 15), 3, 0x800),
        0xf0..=0xf4 => (u32::from(a & 7), 4, 0x10000),
        _ => return None,
    };
    for &b in bytes.get(1..n)? {
        if b & 0xc0 != 0x80 {
            return None;
        }
        value = (value << 6) | u32::from(b & 63);
    }
    (value >= min && value <= 0x10ffff && !(0xd800..=0xdfff).contains(&value)).then_some((value, n))
}

#[repr(C)]
#[derive(Default)]
pub struct Glyphs {
    bytes: usize,
    columns: usize,
}

struct Run<'a> {
    tables: &'a Unicode,
    previous: u32,
    ascii: bool,
    style: u64,
}

impl Run<'_> {
    fn decode<const MIN: usize>(
        &mut self,
        prefix: &[u8],
        data: &[u8],
        out: &mut [MaybeUninit<u64>],
    ) -> Glyphs {
        if prefix.len() > 3 || self.previous > 0x10ffff {
            return Glyphs::default();
        }
        let mut last = self.tables.properties(self.previous);
        let mut used = 0;
        let mut columns = 0;
        let mut count = 0;
        // When the previous read ended midway through a scalar, bridge
        // only those four bytes. The rest of the input stays borrowed.
        let mut join = [0u8; 4];
        let mut input = data;
        if !prefix.is_empty() {
            let n = data.len().min(4 - prefix.len());
            join[..prefix.len()].copy_from_slice(prefix);
            join[prefix.len()..prefix.len() + n].copy_from_slice(&data[..n]);
            input = &join[..prefix.len() + n];
        }
        while count < 256 && columns < out.len() {
            // UI borders and check marks often introduce a long run of
            // plain text. After a definite break, contiguous printable
            // ASCII has no grapheme properties and takes one column each.
            if self.ascii
                && last == 0
                && self.previous != 0x200d
                && used >= prefix.len()
                && input.first().is_some_and(|b| (32..127).contains(b))
            {
                let limit = input.len().min(256 - count).min(out.len() - columns);
                let start = used;
                for &byte in &input[..limit] {
                    if !(32..127).contains(&byte) {
                        break;
                    }
                    out[columns].write(self.style | (u64::from(byte) << 2));
                    columns += 1;
                    used += 1;
                }
                let n = used - start;
                count += n;
                self.previous = u32::from(input[n - 1]);
                input = &input[n..];
                continue;
            }
            let Some((value, size)) = scalar(input) else {
                break;
            };
            let (width, properties) = if value < 128 {
                if !self.ascii || !(32..127).contains(&value) {
                    break;
                }
                (1, 0)
            } else {
                let width = self.tables.width(value);
                if width == 0
                    || matches!(value,
                    0x200d | 0x1f1e6..=0x1f1ff | 0x1f3fb..=0x1f3ff |
                    0x180b..=0x180d | 0x180f | 0xfe00..=0xfe0f | 0xe0100..=0xe01ef)
                {
                    break;
                }
                (width as usize, self.tables.properties(value))
            };
            if size < prefix.len() && count == 0
                || columns + width > out.len()
                || !separate(self.previous, last, properties)
            {
                break;
            }
            let raw = self.style | (u64::from(value) << 2);
            if width == 2 {
                out[columns].write(raw | WIDE);
                out[columns + 1].write(self.style | TAIL);
            } else {
                out[columns].write(raw);
            }
            count += 1;
            used += size;
            columns += width;
            last = properties;
            self.previous = value;
            input = &data[used - prefix.len()..];
        }
        if count < MIN {
            Glyphs::default()
        } else {
            Glyphs {
                bytes: used,
                columns,
            }
        }
    }
}

/// # Safety
/// Lend the pending and current byte slices and capacity nonoverlapping
/// writable words. Only the returned column prefix is initialized for use.
#[no_mangle]
pub unsafe extern "C" fn phantom_glyphs(
    prefix: *const u8,
    pending: usize,
    data: *const u8,
    n: usize,
    previous: u32,
    ascii: bool,
    style: u64,
    out: *mut MaybeUninit<u64>,
    capacity: usize,
) -> Glyphs {
    let Some(tables) = TABLES.get() else {
        return Glyphs::default();
    };
    Run {
        tables,
        previous,
        ascii,
        style: style & BLANK,
    }
    .decode::<2>(read(prefix, pending), read(data, n), write(out, capacity))
}

/// A styled run must fit in full, including the trailing cell of a wide
/// scalar. Decode into scratch first so falling back never mutates the row.
pub(super) fn styled_cells(
    row: &mut [u64],
    x: usize,
    room: usize,
    bytes: &[u8],
    style: u64,
    previous: u32,
) -> Option<(usize, u32)> {
    let mut run = Run {
        tables: TABLES.get()?,
        previous,
        ascii: true,
        style,
    };
    let mut scratch = [MaybeUninit::<u64>::uninit(); 256];
    let batch = run.decode::<1>(&[], bytes, &mut scratch[..room.min(256)]);
    if batch.bytes != bytes.len() || batch.columns == 0 {
        return None;
    }
    repair(row, x, x + batch.columns);
    for (dst, cell) in row[x..].iter_mut().zip(&scratch[..batch.columns]) {
        // decode initializes exactly this prefix, including wide tails.
        *dst = unsafe { cell.assume_init() };
    }
    Some((batch.columns, run.previous))
}

// A write starting on a wide tail erases the orphaned head. A write
// ending between a head and tail erases the orphaned tail. Preserve
// background, style, protection, hyperlink and OSC 133 semantic bits.
#[inline]
pub(super) fn repair(row: &mut [u64], start: usize, end: usize) {
    if start > 0 && row[start] & WIDTH == TAIL {
        row[start - 1] &= BLANK;
    }
    if end < row.len() && row[end] & WIDTH == TAIL {
        row[end] &= BLANK;
    }
}

/// # Safety
/// Lend an exclusive, initialized packed row and a disjoint ASCII slice.
#[no_mangle]
pub unsafe extern "C" fn phantom_ascii_cells(
    row: *mut u64,
    width: usize,
    x: usize,
    data: *const u8,
    n: usize,
    style: u64,
) {
    if n == 0 || x >= width || n > width - x {
        return;
    }
    ascii_cells(write(row, width), x, read(data, n), style);
}

/// A nonempty printable run that fits on this row.
#[inline]
pub(super) fn ascii_cells(row: &mut [u64], x: usize, bytes: &[u8], style: u64) {
    let n = bytes.len();
    repair(row, x, x + n);
    let cells = &mut row[x..][..n];
    // Short styled fragments are common in CLI prompts. Keep them out
    // of the vector loop's alignment checks and remainder handling.
    if n <= 8 {
        for i in 0..8 {
            if i == n {
                break;
            }
            cells[i] = style | (u64::from(bytes[i]) << 2);
        }
        return;
    }
    for (cell, &byte) in cells.iter_mut().zip(bytes) {
        *cell = style | (u64::from(byte) << 2);
    }
}

/// # Safety
/// Lend an exclusive initialized row and a separate prefix of cells from
/// phantom_glyphs. Returns the number of columns written to this row.
#[no_mangle]
pub unsafe extern "C" fn phantom_put_cells(
    row: *mut u64,
    width: usize,
    x: usize,
    available: usize,
    glyphs: *const u64,
    n: usize,
) -> usize {
    let take = available.min(n).min(width.saturating_sub(x));
    if take == 0 {
        return 0;
    }
    let source = read(glyphs, take);
    let take = take - usize::from(source[take - 1] & WIDTH == WIDE);
    if take == 0 {
        return 0;
    }
    let row = write(row, width);
    repair(row, x, x + take);
    row[x..x + take].copy_from_slice(&source[..take]);
    take
}

/// # Safety
/// Lend an initialized prefix of packed cells and its decoding arena.
#[no_mangle]
pub unsafe extern "C" fn phantom_text_end(
    row: *const u64,
    width: usize,
    arena: &super::arena::Arena,
) -> usize {
    for (i, &cell) in read(row, width).iter().enumerate().rev() {
        if super::cells::has_text(cell, arena) {
            let size = match cell & WIDTH {
                0 => 1,
                WIDE => 2,
                _ => 0,
            };
            return (i + size).min(width);
        }
    }
    0
}

#[repr(C)]
pub struct GridRow {
    cells: *const u64,
    count: usize,
}

/// # Safety
/// Borrow each live row's already-trimmed prefix and a separate writable
/// array of capacity lengths. The caller keeps every row alive until return.
#[no_mangle]
pub unsafe extern "C" fn phantom_reflow(
    rows: *const GridRow,
    count: usize,
    columns: usize,
    lengths: *mut usize,
    capacity: usize,
) -> usize {
    let rows = read(rows, count);
    let Some(mut left) = rows.iter().try_fold(0usize, |n, r| n.checked_add(r.count)) else {
        return 0;
    };
    if columns == 0 || rows.iter().any(|r| r.cells.is_null() && r.count != 0) {
        return 0;
    }
    let out = write(lengths, capacity);
    let mut row = 0;
    let mut offset = 0;
    let mut used = 0;
    while left != 0 {
        if used == capacity {
            return 0;
        }
        let mut take = left.min(columns);
        offset += take;
        while offset > rows[row].count {
            offset -= rows[row].count;
            row += 1;
        }
        // A wide head at the new margin travels with its tail. Make
        // progress even for a single-column target.
        if take == columns && take > 1 && *rows[row].cells.add(offset - 1) & WIDTH == WIDE {
            take -= 1;
            offset -= 1;
        }
        out[used] = take;
        used += 1;
        left -= take;
    }
    used
}

#[cfg(test)]
pub(super) fn test_unicode() {
    TABLES.get_or_init(tests::tables);
}

#[cfg(test)]
mod tests {
    use super::*;

    // Unicode tables in the production process are lent by SwiftTerm. The
    // miniature fixture includes narrow, wide, combining and control values.
    pub(super) fn tables() -> Unicode {
        let mut wi = [0; PAGES];
        let mut bi = [0; PAGES];
        wi[0x4e] = 1;
        wi[3] = 2;
        bi[3] = 1;
        let mut widths = vec![0xaa; 64]; // one column
        widths.extend([0xff; 64]); // two columns
        widths.extend([0x55; 64]); // zero columns
        let mut breaks = vec![0; 256];
        breaks.extend([0x10; 256]);
        Unicode::new(&wi, &widths, &bi, &breaks).unwrap()
    }

    const STYLE: u64 = (23 << 26) | (29 << 45) | (6 << 61);
    fn cell(c: char) -> u64 {
        STYLE | ((c as u64) << 2)
    }

    fn batch(prefix: &[u8], data: &[u8], ascii: bool, capacity: usize) -> (usize, Vec<u64>) {
        let mut out = vec![MaybeUninit::uninit(); capacity];
        let result = Run {
            tables: &tables(),
            previous: 0,
            ascii,
            style: STYLE,
        }
        .decode::<2>(prefix, data, &mut out);
        let values = out
            .into_iter()
            .take(result.columns)
            .map(|word| unsafe { word.assume_init() })
            .collect();
        (result.bytes, values)
    }

    #[test]
    fn styled_wide_and_narrow_runs_commit_whole_or_leave_the_row_untouched() {
        TABLES.get_or_init(tables);
        let mut row = [0; 8];
        let text = "中é".as_bytes();
        assert_eq!(styled_cells(&mut row, 1, 2, text, STYLE, 65), None);
        assert_eq!(
            styled_cells(&mut row, 1, 3, "e\u{301}".as_bytes(), STYLE, 65),
            None
        );
        assert_eq!(row, [0; 8]);
        assert_eq!(
            styled_cells(&mut row, 1, 3, text, STYLE, 65),
            Some((3, 'é' as u32))
        );
        assert_eq!(&row[1..4], &[cell('中') | WIDE, STYLE | TAIL, cell('é')]);
        assert_eq!(
            styled_cells(&mut row, 2, 1, "✓".as_bytes(), STYLE, 65),
            Some((1, '✓' as u32))
        );
        assert_eq!(row[1], STYLE);
        assert_eq!(row[2], cell('✓'));
    }

    #[test]
    fn every_scalar_and_truncated_prefix() {
        let mut bytes = [0; 4];
        for c in char::MIN..=char::MAX {
            let text = c.encode_utf8(&mut bytes).as_bytes();
            assert_eq!(scalar(text), Some((c as u32, text.len())));
            assert_eq!(scalar(&text[..text.len() - 1]), None);
        }
        for input in [
            b"\x80".as_slice(),
            b"\xc0\x80",
            b"\xe0\x80\x80",
            b"\xed\xa0\x80",
            b"\xf4\x90\x80\x80",
            b"\xf0\x80\x80\x80",
            b"\xe1\xbf\x7f",
            b"\xff",
        ] {
            assert!(scalar(input).is_none());
        }
    }

    #[test]
    fn windows_split_only_at_complete_cells() {
        for first in ['中', 'é', '🧰'] {
            let text = format!("{first}a中");
            let bytes = text.as_bytes();
            let mut expected = if first == '中' {
                vec![cell(first) | WIDE, STYLE | TAIL]
            } else {
                vec![cell(first)]
            };
            expected.extend([cell('a'), cell('中') | WIDE, STYLE | TAIL]);
            for at in 0..first.len_utf8() {
                let (read, cells) = batch(&bytes[..at], &bytes[at..], true, 512);
                assert_eq!(read, bytes.len());
                assert_eq!(cells, expected);
                let (read, cells) = batch(&bytes[..at], &bytes[at..], true, expected.len() - 1);
                assert_eq!(read, first.len_utf8() + 1);
                assert_eq!(cells, expected[..expected.len() - 2]);
            }
        }
        let many = "中".repeat(400);
        let (read, cells) = batch(&[], many.as_bytes(), true, 1024);
        assert_eq!((read, cells.len()), (256 * 3, 512));
        assert_eq!(batch(&[], b"x", true, 512).0, 0);
        assert_eq!(batch(&[], "中a中".as_bytes(), false, 512).0, 0);
        assert_eq!(batch(&[0xe4], &[0xb8], true, 512).0, 0);
        assert_eq!(batch(&[0x61, 0x62], b"cd", true, 512).0, 0);
    }

    #[test]
    fn difficult_clusters_and_incomplete_input_go_back_to_host() {
        for suffix in [
            "\u{301}",
            "\u{200d}",
            "🇨🇭",
            "🏿",
            "\u{fe0f}",
            "\u{e0100}",
            "\u{180f}",
        ] {
            let bytes = format!("ok{suffix}end");
            assert_eq!(batch(&[], bytes.as_bytes(), true, 512).0, 2);
        }
        assert_eq!(batch(&[], b"ok\xe2\x82", true, 512).0, 2);
        assert!(!separate(0x1100, 1, 2)); // Hangul L + V
        assert!(!separate(0x200d, 0x10, 0));
        assert!(!separate(0x094d, 0x80, 0x40)); // Indic linker
        assert!(!separate(0x0600, 8, 0));
        assert!(separate(0x0600, 8, 6));
        assert!(Unicode::new(&[], &[], &[], &[]).is_none());
        assert!(Unicode::new(&[1; PAGES], &[0; 64], &[0; PAGES], &[0; 256]).is_none());
    }

    #[test]
    fn short_ascii_and_mixed_runs_respect_slices_and_batch_limits() {
        let bytes = b"0123456789abcdefghijklmnop";
        for n in 0..=bytes.len() {
            let mut row = [0u64; 28];
            unsafe { phantom_ascii_cells(row.as_mut_ptr(), 28, 1, bytes.as_ptr(), n, STYLE) };
            assert_eq!(row[0], 0);
            for (&got, &byte) in row[1..].iter().zip(&bytes[..n]) {
                assert_eq!(got, cell(char::from(byte)));
            }
            assert_eq!(row[n + 1], 0);
        }
        let text = format!("中{}中", "a".repeat(260));
        let (consumed, cells) = batch(&[], text.as_bytes(), true, 512);
        assert_eq!(consumed, 3 + 255);
        assert_eq!(cells.len(), 257);
        assert!(cells[2..].iter().all(|&word| word == cell('a')));
        assert_eq!(batch(&[], text.as_bytes(), true, 4).0, 5);
        assert_eq!(batch(&[], b"ab\x7fcd", true, 512).0, 2);
    }

    #[test]
    fn partial_writes_repair_both_seams_without_losing_style() {
        let head = cell('中') | WIDE | (1 << 44);
        let tail = STYLE | TAIL | (1 << 44);
        let mut row = [head, tail, head, tail, cell('x')];
        unsafe {
            phantom_ascii_cells(row.as_mut_ptr(), 5, 1, b"ab".as_ptr(), 2, 0);
        }
        assert_eq!(
            row,
            [
                head & BLANK,
                (b'a' as u64) << 2,
                (b'b' as u64) << 2,
                tail & BLANK,
                cell('x')
            ]
        );
        let mut row = [head, tail, head, tail, cell('x')];
        let next = [head, tail, head, tail];
        unsafe {
            assert_eq!(
                phantom_put_cells(row.as_mut_ptr(), 5, 1, 3, next.as_ptr(), 4),
                2
            );
            assert_eq!(
                phantom_put_cells(row.as_mut_ptr(), 5, 4, 1, next.as_ptr(), 4),
                0
            );
            assert_eq!(
                phantom_put_cells(row.as_mut_ptr(), 5, 99, 2, next.as_ptr(), 4),
                0
            );
        }
        assert_eq!(row, [head & BLANK, head, tail, tail & BLANK, cell('x')]);
    }

    #[test]
    fn trailing_blanks_backgrounds_and_graphemes() {
        let mut arena = crate::arena::Arena::new(0, 2);
        let cluster = ((arena.intern(&[101, 0x301]) as u64) << 2) | 1;
        let end = |r: &[u64]| unsafe { phantom_text_end(r.as_ptr(), r.len(), &arena) };
        assert_eq!(end(&[]), 0);
        assert_eq!(end(&[STYLE, cell('a') | 2, cell('b') | 3]), 0);
        assert_eq!(end(&[cell(' '), STYLE]), 1);
        assert_eq!(end(&[cell('中') | WIDE, STYLE | TAIL, STYLE]), 2);
        assert_eq!(end(&[cell('中') | WIDE]), 1);
        assert_eq!(end(&[1, STYLE]), 0);
        assert_eq!(end(&[cluster, STYLE]), 1);
        assert_eq!(end(&[cluster | WIDE, TAIL, STYLE]), 2);
        assert_eq!(end(&[1, cell('x')]), 2);
    }

    #[test]
    fn reflow_matches_flat_cells_over_empty_and_short_rows() {
        let mut cells = Vec::new();
        for i in 0..243 {
            if i % 3 == 0 {
                cells.extend([WIDE, TAIL]);
            } else {
                cells.push(cell('a'));
            }
        }
        for old in [1, 2, 3, 7, 41, 60, 199] {
            let rows: Vec<_> = cells
                .chunks(old)
                .flat_map(|part| {
                    [
                        GridRow {
                            cells: std::ptr::null(),
                            count: 0,
                        },
                        GridRow {
                            cells: part.as_ptr(),
                            count: part.len(),
                        },
                    ]
                })
                .collect();
            for new in 1..=385 {
                let mut expected = Vec::new();
                let mut len = 0;
                for (i, &c) in cells.iter().enumerate() {
                    if len == new || (c == WIDE && new > 1 && len == new - 1) {
                        expected.push(len);
                        len = 0;
                    }
                    len += 1;
                    if i + 1 == cells.len() {
                        expected.push(len);
                    }
                }
                let mut out = vec![0; (cells.len() - 1) / (new - 1).max(1) + 1];
                let count = unsafe {
                    phantom_reflow(rows.as_ptr(), rows.len(), new, out.as_mut_ptr(), out.len())
                };
                assert_eq!(&out[..count], expected.as_slice());
                assert_eq!(
                    unsafe {
                        phantom_reflow(rows.as_ptr(), rows.len(), new, out.as_mut_ptr(), count - 1)
                    },
                    0
                );
            }
        }
    }
}
