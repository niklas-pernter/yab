//! Select Graphic Rendition (CSI m). Compute a single edit for the host
//! without exposing Swift enum storage or retaining the parameter slice.
use super::read;

// SwiftTerm's CharacterStyle bits. The overlay pins CharData.swift.
const BOLD: u8 = 1;
const UNDERLINE: u8 = 2;
pub(super) const BLINK: u8 = 4;
const INVERSE: u8 = 8;
const INVISIBLE: u8 = 16;
const DIM: u8 = 32;
const ITALIC: u8 = 64;
const STRIKE: u8 = 128;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
#[repr(C)]
struct Color {
    kind: u8,
    r: u8,
    g: u8,
    b: u8,
}

impl Color {
    const RESET: Self = Self {
        kind: 1,
        r: 0,
        g: 0,
        b: 0,
    };

    fn indexed(n: isize) -> Self {
        Self {
            kind: 2,
            r: channel(n),
            ..Self::default()
        }
    }

    fn rgb(values: &[isize]) -> Self {
        Self {
            kind: 3,
            r: channel(values[0]),
            g: channel(values[1]),
            b: channel(values[2]),
        }
    }
}

fn channel(value: isize) -> u8 {
    value.clamp(0, 255) as u8
}

#[repr(C)]
#[derive(Default, Debug)]
pub struct Rendition {
    foreground: Color,
    background: Color,
    line: Color,
    style: u8,
    underline: u8,
}

fn extended(input: &[isize], colons: u64) -> (Option<Color>, usize) {
    // A colon chain includes its optional color space and any unused
    // subparameters. A semicolon list ends immediately after the channels.
    let chain = colons & 1 != 0;
    let n = if chain {
        (colons.trailing_ones() as usize).min(input.len())
    } else {
        input.len()
    };
    match &input[..n] {
        [2, _, r, g, b, ..] if chain => (Some(Color::rgb(&[*r, *g, *b])), n),
        [2, rgb @ ..] if rgb.len() >= 3 => (Some(Color::rgb(rgb)), if chain { n } else { 4 }),
        [5, index, ..] => (Some(Color::indexed(*index)), if chain { n } else { 2 }),
        _ => (None, if chain { n } else { 1 }),
    }
}

impl Rendition {
    fn line_style(&mut self, code: isize) {
        self.underline = match code {
            0..=5 => code as u8,
            _ => 1,
        };
        if self.underline == 0 {
            self.style &= !UNDERLINE;
        } else {
            self.style |= UNDERLINE;
        }
    }

    fn apply(mut self, params: &[isize], colons: u64) -> Self {
        let mut i = 0;
        while i < params.len() {
            let p = params[i];
            let separators = colons >> i;
            i += 1;
            match p {
                0 => {
                    self = Self {
                        foreground: Color::RESET,
                        background: Color::RESET,
                        line: Color::RESET,
                        ..Self::default()
                    }
                }
                1 => self.style |= BOLD,
                2 => self.style |= DIM,
                3 => self.style |= ITALIC,
                4 if separators & 1 != 0 && i < params.len() => {
                    self.line_style(params[i]);
                    i += 1;
                }
                4 => self.line_style(1),
                5 => self.style |= BLINK,
                7 => self.style |= INVERSE,
                8 => self.style |= INVISIBLE,
                9 => self.style |= STRIKE,
                21 => self.line_style(2),
                22 => self.style &= !(BOLD | DIM),
                23 => self.style &= !ITALIC,
                24 => self.line_style(0),
                25 => self.style &= !BLINK,
                27 => self.style &= !INVERSE,
                28 => self.style &= !INVISIBLE,
                29 => self.style &= !STRIKE,
                30..=37 => self.foreground = Color::indexed(p - 30),
                40..=47 => self.background = Color::indexed(p - 40),
                90..=97 => self.foreground = Color::indexed(p - 90 + 8),
                100..=107 => self.background = Color::indexed(p - 100 + 8),
                38 | 48 | 58 => {
                    let (color, used) = extended(&params[i..], separators);
                    i += used;
                    if let Some(color) = color {
                        match p {
                            38 => self.foreground = color,
                            48 => self.background = color,
                            _ => self.line = color,
                        }
                    }
                }
                39 => self.foreground = Color::RESET,
                49 => self.background = Color::RESET,
                59 => self.line = Color::RESET,
                _ => {}
            }
        }
        self
    }
}

// Match the pinned SwiftTerm InternedAttributeKey, including the presence
// bit that distinguishes a missing underline color from a default one.
const COLOR_MASK: u64 = (1 << 26) - 1;
impl Color {
    fn key(self, old: u64, presence: u64) -> u64 {
        match self.kind {
            1 => 0,
            2 => presence | (2 << 24) | u64::from(self.r),
            3 => {
                presence
                    | (3 << 24)
                    | (u64::from(self.r) << 16)
                    | (u64::from(self.g) << 8)
                    | u64::from(self.b)
            }
            _ => old,
        }
    }
}

pub(super) fn cached_key(
    [base, line]: [u64; 2],
    params: &[isize],
    colons: u64,
) -> Option<[u64; 2]> {
    let edit = Rendition {
        style: (base >> 52) as u8,
        underline: (base >> 60) as u8,
        ..Rendition::default()
    }
    .apply(params, colons);
    let background = (base >> 26) & COLOR_MASK;
    // A background change also rebuilds the native erase cells.
    if edit.background.key(background, 0) != background {
        return None;
    }
    Some([
        edit.foreground.key(base & COLOR_MASK, 0)
            | (background << 26)
            | (u64::from(edit.style) << 52)
            | (u64::from(edit.underline) << 60),
        edit.line.key(line, 1 << 26),
    ])
}

/// # Safety
/// Borrow count initialized CSI parameters for this call.
#[no_mangle]
pub unsafe extern "C" fn phantom_sgr(
    params: *const isize,
    count: usize,
    colons: u64,
    style: u8,
    underline: u8,
) -> Rendition {
    let current = Rendition {
        style,
        underline,
        ..Rendition::default()
    };
    if count > 24 {
        return current;
    }
    current.apply(unsafe { read(params, count) }, colons)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vt::csi;

    fn sgr(data: &[u8]) -> Rendition {
        let mut slots = [0; 24];
        let command = csi(data, &mut slots).unwrap();
        unsafe { phantom_sgr(slots.as_ptr(), command.count, command.colons, 0, 0) }
    }

    #[test]
    fn mixed_separators_leave_following_options_intact() {
        let r = sgr(b"\x1b[38:2::12:330:1;48;2;4;5;6;4:3;58:5:42;1m");
        assert_eq!(r.foreground, Color::rgb(&[12, 255, 1]));
        assert_eq!(r.background, Color::rgb(&[4, 5, 6]));
        assert_eq!(r.line, Color::indexed(42));
        assert_eq!(r.style, BOLD | UNDERLINE);
        assert_eq!(r.underline, 3);
        let r = sgr(b"\x1b[38:2:1:2:3;48:5:1000;4:0;2m");
        assert_eq!(r.foreground, Color::rgb(&[1, 2, 3]));
        assert_eq!(r.background, Color::indexed(255));
        assert_eq!(r.style, DIM);
    }

    #[test]
    fn inherited_reset_and_incomplete_color_are_distinct() {
        let r = sgr(b"\x1b[92;38:2:3;4:6;107;58;5;14;59m");
        assert_eq!(r.foreground, Color::indexed(10));
        assert_eq!(r.background, Color::indexed(15));
        assert_eq!(r.line, Color::RESET);
        assert_eq!(r.underline, 1);
        let r = sgr(b"\x1b[31;0;5;8;25;38m");
        assert_eq!(r.style, INVISIBLE);
        assert_eq!(r.foreground, Color::RESET);
        let r = Rendition {
            style: 255,
            underline: 4,
            ..Rendition::default()
        }
        .apply(&[22, 23, 24, 25, 27, 28, 29], 0);
        assert_eq!(r.style, 0);
        assert_eq!(r.underline, 0);
        assert_eq!(r.foreground, Color::default());
    }
}
