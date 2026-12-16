//! Resolve consecutive cached SGR commands and their text without repeatedly
//! reconstructing native attributes. Lookahead never advances the VT parser.
//! The host commits each offset only as it prints that run.
use super::{arena::Arena, read, rendition::cached_key, stream::print_span, vt::csi, write};

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct StyledRun {
    pub(super) end: usize,
    pub(super) length: usize,
    pub(super) ascii: usize,
    pub(super) colons: u64,
    pub(super) style: u16,
}

fn plan(
    arena: &Arena,
    style: u16,
    first: &[isize],
    mut colons: u64,
    input: &[u8],
    mut position: usize,
    runs: &mut [StyledRun],
) -> usize {
    if position > input.len() || !(1..=24).contains(&first.len()) {
        return 0;
    }
    let Some(mut key) = arena.key(style) else {
        return 0;
    };
    let mut values = [0; 24];
    let mut used = 0;
    for run in runs {
        let params = if used == 0 {
            first
        } else {
            let tail = &input[position..];
            let Some(command) = csi(tail, &mut values) else {
                break;
            };
            if command.prefix
                || command.intermediate + 1 != command.length
                || tail[command.length - 1] != b'm'
            {
                break;
            }
            colons = command.colons;
            position += command.length;
            &values[..command.count]
        };
        let Some(next) = cached_key(key, params, colons) else {
            break;
        };
        let Some(id) = arena.existing_style(next) else {
            break;
        };
        key = next;
        let (length, ascii) = print_span(&input[position..]);
        position += length;
        *run = StyledRun {
            end: position,
            length,
            ascii,
            colons,
            style: id,
        };
        used += 1;
        if input.get(position) != Some(&27) {
            break;
        }
    }
    used
}

/// # Safety
/// The current command's parameters and input are borrowed until return.
/// The caller lends capacity initialized, disjoint writable descriptors.
#[no_mangle]
pub unsafe extern "C" fn phantom_style_runs(
    arena: &Arena,
    style: u16,
    parameters: *const isize,
    count: usize,
    colons: u64,
    input: *const u8,
    size: usize,
    position: usize,
    runs: *mut StyledRun,
    capacity: usize,
) -> usize {
    plan(
        arena,
        style,
        unsafe { read(parameters, count) },
        colons,
        unsafe { read(input, size) },
        position,
        unsafe { write(runs, capacity) },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena::phantom_arena_style;

    #[test]
    fn color_and_reset_keep_byte_offsets_and_utf8_boundaries() {
        let mut arena = Arena::new(4, 1);
        assert_eq!(phantom_arena_style(&mut arena, 0x0200_0001, 0), 1);
        let mut runs = [StyledRun::default(); 4];
        let data = b"\x1b[31ma\xc3\xa9\x1b[0m.\x1b[31m\xf0\x9f";
        let n = plan(&arena, 0, &[31], 0, data, 5, &mut runs);
        assert_eq!(n, 3);
        assert_eq!(
            (runs[0].end, runs[0].ascii, runs[0].length, runs[0].style),
            (8, 1, 3, 1)
        );
        assert_eq!((runs[1].end, runs[1].style), (13, 0));
        assert_eq!(
            (runs[2].end, runs[2].ascii, runs[2].length),
            (data.len(), 0, 2)
        );
    }

    #[test]
    fn unknown_styles_controls_and_incomplete_commands_stay_with_dispatcher() {
        let mut arena = Arena::new(4, 1);
        let mut runs = [StyledRun::default(); 3];
        assert_eq!(plan(&arena, 0, &[31], 0, b"?", 0, &mut runs), 0);
        // Even if known, a background change must also refresh erase cells.
        phantom_arena_style(&mut arena, 0x0200_0001 << 26, 0);
        for tail in [
            "\x1b[41m", "\x1b[31m", "\x1b[?0m", "\x1b[0 m", "\x1b[1", "\x1b[2K", "\r\n",
        ] {
            let input = format!("text{tail}");
            assert_eq!(plan(&arena, 0, &[0], 0, input.as_bytes(), 0, &mut runs), 1);
            assert_eq!(runs[0].end, 4);
        }
        assert_eq!(phantom_arena_style(&mut arena, 0x0200_0001, 0), 2);
    }

    #[test]
    fn colon_options_use_the_same_key_as_native_cells() {
        let mut arena = Arena::new(4, 1);
        // Curly underline, truecolor foreground and indexed underline color.
        let word = (3 << 60) | (2 << 52) | 0x0301_0203;
        phantom_arena_style(&mut arena, word, 0x0600_0009);
        let input = b"\x1b[4:3;38:2::1:2:3;58:5:9mword\x1b[0m";
        let mut runs = [StyledRun::default(); 2];
        assert_eq!(plan(&arena, 0, &[0], 0, input, 0, &mut runs), 2);
        assert_eq!((runs[0].end, runs[1].end), (0, input.len() - 4));
        assert_eq!(runs[1].style, 1);
        assert_ne!(runs[1].colons, 0);
    }
}
