//! VT cursor addressing. All coordinates and margins are zero-based and
//! inclusive. The terminal applies the result to its active screen buffer.
use super::read;
use std::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Screen {
    pub(super) x: isize,
    pub(super) y: isize,
    pub(super) cols: isize,
    pub(super) rows: isize,
    pub(super) left: isize,
    pub(super) right: isize,
    pub(super) top: isize,
    pub(super) bottom: isize,
    pub(super) margins: bool,
    pub(super) origin: bool,
}

#[repr(C)]
#[derive(Debug, PartialEq)]
pub struct Position {
    pub(super) x: isize,
    pub(super) y: isize,
}

impl Screen {
    pub(super) fn bounds(mut self) -> Self {
        self.cols = self.cols.max(1);
        self.rows = self.rows.max(1);
        self.left = self.left.clamp(0, self.cols - 1);
        self.right = self.right.clamp(self.left, self.cols - 1);
        self.top = self.top.clamp(0, self.rows - 1);
        self.bottom = self.bottom.clamp(self.top, self.rows - 1);
        self
    }
}

// Use the final CSI byte. H takes zero-based offsets from setCursor.
// Code zero restricts existing coordinates without changing the origin.
#[no_mangle]
pub extern "C" fn phantom_motion(screen: Screen, command: u8, p: isize, q: isize) -> Position {
    let s = screen.bounds();
    let last = s.cols - 1;
    let end = s.rows - 1;
    let left = if s.margins && s.x >= s.left {
        s.left
    } else {
        0
    };
    let right = if s.margins && s.x <= s.right {
        s.right
    } else {
        last
    };
    let dx = if s.margins && s.origin { s.left } else { 0 };
    let (dy, limit) = if s.origin {
        (s.top, s.bottom)
    } else {
        (0, end)
    };
    let mut result = Position { x: s.x, y: s.y };
    let distance = p.max(1);
    match command {
        0 => {
            result.x = s.x.clamp(0, last);
            result.y = s.y.clamp(dy, limit);
        }
        b'A' | b'F' => {
            let top = if s.y < s.top { 0 } else { s.top };
            result.y = s.y.saturating_sub(distance).max(top);
            if command == b'F' {
                result.x = s.left;
            }
        }
        b'B' | b'E' => {
            let bottom = if s.y > s.bottom { end } else { s.bottom };
            result.y = s.y.saturating_add(distance).min(bottom);
            if command == b'E' {
                result.x = s.left;
            }
        }
        b'C' => result.x = s.x.saturating_add(distance).min(right),
        b'D' => result.x = s.x.saturating_sub(distance).max(left),
        b'\r' => result.x = left,
        b'a' => result.x = s.x.saturating_add(distance).min(last),
        b'e' => result.y = s.y.saturating_add(distance).min(end),
        b'G' | 0x60 => {
            let edge = if s.margins && s.origin { s.right } else { last };
            result.x = dx.saturating_add(distance - 1).min(edge);
        }
        b'd' => result.y = dy.saturating_add(distance - 1).min(limit),
        b'H' => {
            result.x = dx.saturating_add(q).clamp(0, last);
            result.y = dy.saturating_add(p).clamp(dy, limit);
        }
        b'f' => {
            // HVP uses the physical screen edge even in origin mode.
            result.x = dx.saturating_add(q.max(1) - 1).min(last);
            result.y = dy.saturating_add(distance - 1).min(end);
        }
        _ => {}
    }
    result
}

type Wrapped = unsafe extern "C" fn(*mut c_void, isize) -> bool;

#[repr(C)]
#[derive(Default)]
pub struct MotionRun {
    consumed: usize,
    x: isize,
    y: isize,
    first_dirty: isize,
    last_dirty: isize,
}

/// Apply consecutive, complete cursor commands to one screen. The parser
/// already owns the first command. Stop before any command with callbacks,
/// reverse wrapping, a private prefix, or a partial escape sequence.
///
/// # Safety
/// The suffix after the first CSI is readable for length bytes.
#[no_mangle]
pub unsafe extern "C" fn phantom_motion_run(
    mut screen: Screen,
    first: u8,
    p: isize,
    q: isize,
    reverse_wrap: bool,
    suffix: *const u8,
    length: usize,
) -> MotionRun {
    let bytes = unsafe { read(suffix, length) };
    let mut result = MotionRun {
        first_dirty: isize::MAX,
        last_dirty: -1,
        ..MotionRun::default()
    };
    let mut command = (first, p, q, 0);
    loop {
        let (code, a, b, size) = command;
        let next = match code {
            b'D' if reverse_wrap => break,
            b'H' => {
                let next = phantom_motion(screen, code, a.max(1) - 1, b.max(1) - 1);
                result.first_dirty = result.first_dirty.min(screen.y).min(next.y);
                result.last_dirty = result.last_dirty.max(screen.y).max(next.y);
                next
            }
            b'A'..=b'G' | b'a' | b'd'..=b'f' => phantom_motion(screen, code, a, b),
            b'\x60' => phantom_motion(screen, b'G', a, b),
            _ => break,
        };
        screen.x = next.x;
        screen.y = next.y;
        result.consumed += size;
        let rest = &bytes[result.consumed..];
        let mut args = [0; 2];
        let Some(seq) = super::vt::csi(rest, &mut args) else {
            break;
        };
        if seq.prefix || seq.colons != 0 || seq.intermediate + 1 != seq.length {
            break;
        }
        command = (rest[seq.length - 1], args[0], args[1], seq.length);
    }
    result.x = screen.x;
    result.y = screen.y;
    result
}

/// # Safety
/// The host lends its active buffer for synchronous wrapped-line queries.
/// A query is made only when crossing a row boundary in DEC mode 45.
#[no_mangle]
pub unsafe extern "C" fn phantom_wrap_back(
    screen: Screen,
    count: isize,
    pending: bool,
    extended: bool,
    context: *mut c_void,
    wrapped: Wrapped,
) -> Position {
    let s = screen.bounds();
    let mut at = phantom_motion(s, 0, 0, 0);
    let left = if s.margins && at.x >= s.left {
        s.left
    } else {
        0
    };
    let right = if s.margins { s.right } else { s.cols - 1 };
    let mut n = count.saturating_sub(isize::from(pending));
    while n > 0 {
        if n <= at.x - left {
            at.x -= n;
            break;
        }
        n -= at.x - left + 1;
        at.x = left;
        if extended && at.y == s.top {
            at.y = s.bottom;
            // Mode 1045 cycles through the whole scroll region.
            if let Some(area) = (right - left + 1).checked_mul(s.bottom - s.top + 1) {
                n %= area;
            }
        } else if at.y > 0 && (extended || (at.y != s.top && unsafe { wrapped(context, at.y) })) {
            at.y -= 1;
        } else {
            break;
        }
        at.x = right;
    }
    at
}

/// # Safety
/// Lend size initialized stop flags. Walk the row once even when the
/// requested count exceeds the number of stops before the margin.
#[no_mangle]
pub unsafe extern "C" fn phantom_tab_stop(
    flags: *const bool,
    size: usize,
    from: isize,
    edge: isize,
    count: isize,
    forward: bool,
) -> isize {
    let flags = unsafe { read(flags, size) };
    let edge = edge.max(0);
    let mut x = from.clamp(0, size as isize);
    let mut remaining = count.max(1);
    if forward {
        while x < edge && x < size as isize - 1 {
            x += 1;
            if flags[x as usize] {
                remaining -= 1;
                if remaining == 0 {
                    return x;
                }
            }
        }
        edge
    } else {
        while x > 0 {
            x -= 1;
            if flags[x as usize] {
                remaining -= 1;
                if remaining == 0 {
                    break;
                }
            }
        }
        x.min(edge)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const DISPLAY: Screen = Screen {
        x: 4,
        y: 3,
        cols: 80,
        rows: 24,
        left: 4,
        right: 70,
        top: 2,
        bottom: 20,
        margins: true,
        origin: true,
    };

    #[test]
    fn cursor_batch_respects_margins_dirty_extents_and_parser_boundaries() {
        let run = |bytes: &[u8], reverse| unsafe {
            phantom_motion_run(DISPLAY, b'A', 1, 0, reverse, bytes.as_ptr(), bytes.len())
        };
        let prefix = b"\x1b[3;8H\x1b[2D\x1b[5B";
        let result = run(b"\x1b[3;8H\x1b[2D\x1b[5B\x1b[2Ktext", false);
        assert_eq!((result.x, result.y), (9, 9));
        assert_eq!((result.first_dirty, result.last_dirty), (2, 4));
        assert_eq!(result.consumed, prefix.len());
        assert_eq!(run(prefix, true).consumed, b"\x1b[3;8H".len());
        for tail in [
            b"\x1b[?" as &[u8],
            b"\x1b[2",
            b"\x1b[2 A",
            b"\x1b[?2H",
            b"\x1b[5:2f",
            b"\x1b[31m",
        ] {
            assert_eq!(run(tail, false).consumed, 0);
        }
    }

    #[test]
    fn relative_moves_respect_the_starting_region() {
        let outside = Screen {
            x: 75,
            y: 21,
            ..DISPLAY
        };
        assert_eq!(phantom_motion(DISPLAY, b'B', 99, 0).y, 20);
        assert_eq!(phantom_motion(outside, b'B', 99, 0).y, 23);
        assert_eq!(phantom_motion(outside, b'C', 99, 0).x, 79);
        assert_eq!(phantom_motion(DISPLAY, b'C', 99, 0).x, 70);
        assert_eq!(phantom_motion(DISPLAY, b'F', 0, 0), Position { x: 4, y: 2 });
        assert_eq!(phantom_motion(Screen { x: 3, ..DISPLAY }, b'D', 9, 0).x, 0);
    }

    #[test]
    fn addressing_keeps_hvp_and_cup_distinct() {
        assert_eq!(
            phantom_motion(DISPLAY, b'H', 100, 100),
            Position { x: 79, y: 20 }
        );
        assert_eq!(
            phantom_motion(DISPLAY, b'f', 101, 101),
            Position { x: 79, y: 23 }
        );
        assert_eq!(phantom_motion(DISPLAY, b'H', 0, 0), Position { x: 4, y: 2 });
        assert_eq!(phantom_motion(DISPLAY, b'G', 0, 0).x, 4);
        assert_eq!(phantom_motion(DISPLAY, b'G', 100, 0).x, 70);
        assert_eq!(phantom_motion(DISPLAY, b'e', 100, 0).y, 23);
    }

    #[test]
    fn reverse_wrap_counts_pending_cells_and_full_cycles() {
        unsafe extern "C" fn wrapped(_: *mut c_void, y: isize) -> bool {
            y == 3
        }
        let go = |n, pending, extended| unsafe {
            phantom_wrap_back(DISPLAY, n, pending, extended, std::ptr::null_mut(), wrapped)
        };
        assert_eq!(go(1, true, false), Position { x: 4, y: 3 });
        assert_eq!(go(2, true, false), Position { x: 70, y: 2 });
        assert_eq!(go(68, false, false), Position { x: 4, y: 2 });
        assert_eq!(
            go(68 + 67 * 19 * 25, false, true),
            Position { x: 70, y: 20 }
        );
    }

    #[test]
    fn stop_walk_uses_edge_when_exhausted() {
        let flags = [true, false, true, true, false, false, true];
        let step = |from, n, forward| unsafe {
            phantom_tab_stop(flags.as_ptr(), flags.len(), from, 5, n, forward)
        };
        assert_eq!(step(0, 2, true), 3);
        assert_eq!(step(3, 1, true), 5);
        assert_eq!(step(5, 2, false), 2);
        assert_eq!(step(5, 99, false), 0);
    }
}
