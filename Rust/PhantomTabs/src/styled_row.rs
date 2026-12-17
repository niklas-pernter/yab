//! Commit cached color changes and text under one exclusive row borrow.
//! A wrap may scroll and notify the host. Leave the entire run that needs it
//! for SwiftTerm, along with every run after that point.
use crate::{
    grid::{ascii_cells, styled_cells},
    read,
    styled::StyledRun,
    write,
};

#[repr(C)]
#[derive(Default, Debug, PartialEq, Eq)]
pub struct StyledEdit {
    runs: usize,
    columns: usize,
    writes: usize,
}

fn commit(
    row: &mut [u64],
    x: usize,
    room: usize,
    semantic: u8,
    input: &[u8],
    runs: &[StyledRun],
) -> StyledEdit {
    let mut edit = StyledEdit::default();
    if x >= row.len() || room == 0 || room > row.len() - x || semantic >= 7 {
        return edit;
    }
    let mut consumed = 0;
    let mut previous = 0;
    for run in runs {
        if run.ascii > run.length
            || run.ascii > room - edit.columns
            || run.end > input.len()
            || run.length > run.end
            || run.end - run.length < consumed
        {
            break;
        }
        // A reset with no text still determines the style for the next read.
        // Only a nonempty run increments SwiftTerm's content generation.
        if run.length != 0 {
            let style = (u64::from(semantic) << 61) | (u64::from(run.style) << 26);
            let bytes = &input[run.end - run.length..run.end];
            if run.ascii == run.length {
                ascii_cells(row, x + edit.columns, bytes, style);
                previous = u32::from(bytes[bytes.len() - 1]);
                edit.columns += run.length;
            } else {
                // At the start of the borrow only the host knows whether
                // the first scalar joins the preceding cell.
                if edit.columns == 0 && run.ascii == 0 {
                    break;
                }
                let Some((columns, last)) = styled_cells(
                    row,
                    x + edit.columns,
                    room - edit.columns,
                    bytes,
                    style,
                    previous,
                ) else {
                    break;
                };
                edit.columns += columns;
                previous = last;
            }
            edit.writes += 1;
        }
        edit.runs += 1;
        consumed = run.end;
    }
    edit
}

/// # Safety
/// Lend an exclusive initialized row and the disjoint input and matching
/// descriptors from phantom_style_runs. No pointers survive this call.
#[no_mangle]
pub unsafe extern "C" fn phantom_styled_row(
    row: *mut u64,
    width: usize,
    x: usize,
    room: usize,
    semantic: u8,
    input: *const u8,
    size: usize,
    runs: *const StyledRun,
    count: usize,
) -> StyledEdit {
    commit(
        unsafe { write(row, width) },
        x,
        room,
        semantic,
        unsafe { read(input, size) },
        unsafe { read(runs, count) },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        arena::{phantom_arena_style, Arena},
        grid::{TAIL, WIDE},
        styled::phantom_style_runs,
    };

    #[test]
    fn cached_runs_preserve_empty_resets_semantics_and_wide_seams() {
        let mut arena = Arena::new(8, 1);
        assert_eq!(phantom_arena_style(&mut arena, 0x0200_0001, 0), 1);
        let data = b"\x1b[31mgo\x1b[0m..\x1b[31m";
        let mut runs = [StyledRun::default(); 8];
        let count = unsafe {
            phantom_style_runs(
                &arena,
                0,
                [31].as_ptr(),
                1,
                0,
                data.as_ptr(),
                data.len(),
                5,
                runs.as_mut_ptr(),
                runs.len(),
            )
        };
        assert_eq!(count, 3);
        let old = (7 << 26) | (15 << 45);
        let mut row = [old | WIDE, TAIL, 0, 0, WIDE, old | TAIL];
        let edit = unsafe {
            phantom_styled_row(
                row.as_mut_ptr(),
                row.len(),
                1,
                4,
                6,
                data.as_ptr(),
                data.len(),
                runs.as_ptr(),
                count,
            )
        };
        assert_eq!(
            edit,
            StyledEdit {
                runs: 3,
                columns: 4,
                writes: 2
            }
        );
        assert_eq!(runs[edit.runs - 1].style, 1);
        let base = 6_u64 << 61;
        let red = base | (1 << 26);
        let dot = base | (u64::from(b'.') << 2);
        assert_eq!(
            row,
            [
                old,
                red | (u64::from(b'g') << 2),
                red | (u64::from(b'o') << 2),
                dot,
                dot,
                old
            ]
        );
    }

    #[test]
    fn never_partially_applies_a_run_that_needs_wrapping_or_decoding() {
        let data = b"a\x1b[0mbc\x1b[0m\xe2\x82";
        let runs = [
            StyledRun {
                end: 1,
                length: 1,
                ascii: 1,
                ..Default::default()
            },
            StyledRun {
                end: 7,
                length: 2,
                ascii: 2,
                ..Default::default()
            },
            StyledRun {
                end: 13,
                length: 2,
                ascii: 0,
                ..Default::default()
            },
        ];
        for (room, expected, columns) in [(1, 1, 1), (2, 1, 1), (3, 2, 3), (6, 2, 3)] {
            let mut row = [0; 8];
            let edit = commit(&mut row, 2, room, 0, data, &runs);
            assert_eq!(
                edit,
                StyledEdit {
                    runs: expected,
                    columns,
                    writes: expected
                }
            );
            assert_eq!(row[2], u64::from(b'a') << 2);
            assert!(row[2 + columns..].iter().all(|&cell| cell == 0));
        }
    }

    #[test]
    fn invalid_offsets_or_rows_are_untouched() {
        let mut row = [1; 4];
        let first = StyledRun {
            end: 4,
            length: 2,
            ascii: 2,
            ..Default::default()
        };
        for (x, room, end) in [(3, 2, 4), (0, 4, usize::MAX), (1, 2, 0), (usize::MAX, 1, 4)] {
            let runs = [StyledRun { end, ..first }];
            assert_eq!(
                commit(&mut row, x, room, 0, b"text", &runs),
                StyledEdit::default()
            );
            assert_eq!(row, [1; 4]);
        }
    }
}
