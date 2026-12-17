//! Compose an entire line in scratch before changing any visible cells.
//! Both scrolling logs and cursor-addressed progress displays use this path.
//! A style that needs interning or a new erase cell stays with SwiftTerm.
use crate::{
    arena::Arena,
    grid::{ascii_cells, repair, styled_cells},
    rendition::cached_key,
    stream::print_span,
    vt::csi,
};

pub(super) const MAX_COLUMNS: usize = 512;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Pen {
    pub(super) colons: u64,
    pub(super) style: u16,
    pub(super) semantic: u8,
}

impl Pen {
    pub(super) fn change(self, arena: &Arena, params: &[isize], colons: u64) -> Option<Self> {
        let key = cached_key(arena.key(self.style)?, params, colons)?;
        Some(Self {
            style: arena.existing_style(key)?,
            colons,
            ..self
        })
    }

    pub(super) fn bits(self) -> u64 {
        (u64::from(self.semantic) << 61) | (u64::from(self.style) << 26)
    }
}

#[derive(Default, Debug)]
pub(super) struct Line {
    pub bytes: usize,
    pub columns: usize,
    pub writes: usize,
    pub pen: Pen,
}

/// A full text span must fit. Never truncate a wide glyph or take ownership
/// of a split scalar. Stop before an unsupported escape so the parser still
/// sees the original bytes. Each successful SGR leaves the background intact.
pub(super) fn compose(
    arena: &Arena,
    pen: Pen,
    input: &[u8],
    scratch: &mut [u64],
    fresh: bool,
) -> Option<Line> {
    let mut line = Line {
        pen,
        ..Line::default()
    };
    let mut previous = 0;
    let mut params = [0; 24];
    // Bound speculative work even for a long series of empty style changes.
    for _ in 0..64 {
        let tail = &input[line.bytes..];
        if tail.starts_with(b"\x1b[") {
            let Some(command) = csi(tail, &mut params) else {
                break;
            };
            if command.prefix
                || command.intermediate + 1 != command.length
                || tail[command.length - 1] != b'm'
            {
                break;
            }
            let Some(next) = line
                .pen
                .change(arena, &params[..command.count], command.colons)
            else {
                break;
            };
            line.pen = next;
            line.bytes += command.length;
            continue;
        }
        let room = scratch.len() - line.columns;
        let (length, ascii) = print_span(&tail[..tail.len().min(room * 4 + 1)]);
        if length == 0 {
            break;
        }
        if ascii > room || length > room * 4 || (!fresh && line.columns == 0 && ascii == 0) {
            return None;
        }
        let bytes = &tail[..length];
        let bits = line.pen.bits();
        if length == ascii {
            ascii_cells(scratch, line.columns, bytes, bits);
            line.columns += length;
            previous = u32::from(bytes[length - 1]);
        } else {
            let (columns, last) = styled_cells(scratch, line.columns, room, bytes, bits, previous)?;
            line.columns += columns;
            previous = last;
        }
        line.writes += 1;
        line.bytes += length;
    }
    Some(line)
}

pub(super) fn commit(row: &mut [u64], x: usize, cells: &[u64]) {
    if !cells.is_empty() {
        repair(row, x, x + cells.len());
        row[x..x + cells.len()].copy_from_slice(cells);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena::phantom_arena_style;

    #[test]
    fn colors_reset_and_unsupported_background_stops_before_the_command() {
        let mut arena = Arena::new(12, 2);
        assert_eq!(phantom_arena_style(&mut arena, 0x0200_0001, 0), 1);
        let pen = Pen {
            semantic: 2,
            ..Pen::default()
        };
        let input = b"\x1b[31mhi\x1b[0m!\x1b[44mX";
        let mut row = [0; 3];
        let line = compose(&arena, pen, input, &mut row, true).unwrap();
        assert_eq!(&input[line.bytes..], b"\x1b[44mX");
        assert_eq!((line.writes, line.columns, line.pen), (2, 3, pen));
        assert_eq!(row[0], pen.bits() | (1 << 26) | (u64::from(b'h') << 2));
        assert_eq!(row[2], pen.bits() | (u64::from(b'!') << 2));
        assert!(compose(&arena, pen, b"abc\x1b[31md", &mut row, true).is_none());
        assert!(compose(&arena, pen, b"a\xe2\x82", &mut row, true).is_none());
    }
}
