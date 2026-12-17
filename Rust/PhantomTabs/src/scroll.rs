//! Scrollback changes for LF, automatic wraps, IND and CSI S. All row
//! coordinates in the result refer to the pre-scroll buffer except insert,
//! which is the target in the ring after the append and possible eviction.
use crate::cells::Cells;
use crate::motion::Screen;
use crate::stream::{phantom_ring, Ring};
use crate::{read, write};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct State {
    head: usize,
    count: usize,
    capacity: usize,
    base: usize,
    display: usize,
    history: bool,
    reading: bool,
    selecting: bool,
    images: bool,
}

#[repr(C)]
#[derive(Debug, Default)]
pub struct Plan {
    ring: Ring,
    top: usize,
    bottom: usize,
    base: usize,
    display: usize,
    insert: usize,
    action: u8,
    trimmed: bool,
    advance: bool,
    refresh: bool,
}

const RECYCLE: u8 = 1;
const APPEND: u8 = 2;
const INSERT: u8 = 3;
const ROTATE: u8 = 4;
const COLUMNS: u8 = 5;

#[repr(C)]
#[derive(Default)]
pub struct Feed {
    ring: Ring,
    base: usize,
    recycle: bool,
}

/// Plan a complete prefix of plain CRLF rows in one pass. Leave at least
/// one slot between the original cursor and the end of the batch so no
/// row can be recycled before its text is committed.
/// # Safety
/// Lend count parser descriptors and count exclusive feed slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_tail_plan(
    mut state: State,
    cols: usize,
    rows: usize,
    runs: *const super::parser::PrintRun,
    count: usize,
    feeds: *mut Feed,
) -> usize {
    if rows == 0 || cols == 0 || !state.history || state.reading || state.selecting || state.images
    {
        return 0;
    }
    let mut used = 0;
    let plans = unsafe { write(feeds, count) };
    for run in unsafe { read(runs, count) }
        .iter()
        .take(state.capacity.saturating_sub(1))
    {
        if run.ending != 2 || run.ascii != run.length || run.length > cols {
            break;
        }
        let next = phantom_scroll_feed(
            state.head,
            state.count,
            state.capacity,
            state.base,
            rows - 1,
            rows,
            0,
            rows - 1,
        );
        if next.ring.count == 0 {
            break;
        }
        state.head = next.ring.head;
        state.count = next.ring.count;
        state.base = next.base;
        plans[used] = next;
        used += 1;
    }
    used
}

/// # Safety
/// Lend the accepted prefix of parser descriptors, their original bytes
/// and live, exclusively writable row allocations under the terminal lock.
#[no_mangle]
pub unsafe extern "C" fn phantom_tail_write(
    pages: *const Cells,
    runs: *const super::parser::PrintRun,
    count: usize,
    input: *const u8,
    size: usize,
    style: u16,
    semantic: u8,
) -> usize {
    let bytes = unsafe { read(input, size) };
    let bits = (u64::from(style) << 26) | (u64::from(semantic) << 61);
    let mut offset = 0;
    for (page, run) in unsafe { read(pages, count) }
        .iter()
        .zip(unsafe { read(runs, count) })
    {
        if run.length > page.count
            || run.length > bytes.len().saturating_sub(offset)
            || run.length != run.ascii
            || run.ending != 2
            || semantic >= 7
        {
            break;
        }
        let end = offset + run.length;
        if !bytes[end..].starts_with(b"\r\n") {
            break;
        }
        if run.length > 0 {
            super::grid::ascii_cells(
                unsafe { write(page.base, page.count) },
                0,
                &bytes[offset..end],
                bits,
            );
        }
        offset = end + 2;
    }
    offset
}

// The hot LF/CRLF path needs neither a cursor plan nor the full region
// descriptor. Accept exactly the final row of a history-backed screen.
// Other feeds still go through the VT margin and cursor rules.
#[no_mangle]
pub extern "C" fn phantom_scroll_feed(
    head: usize,
    count: usize,
    capacity: usize,
    base: usize,
    y: usize,
    rows: usize,
    top: usize,
    bottom: usize,
) -> Feed {
    if top != 0
        || rows == 0
        || bottom != rows - 1
        || y != bottom
        || base > count
        || rows != count - base
        || head >= capacity
        || count > capacity
    {
        return Feed::default();
    }
    let recycle = count == capacity;
    Feed {
        ring: phantom_ring(head, count, capacity, true, 0),
        base: base + usize::from(!recycle),
        recycle,
    }
}

#[no_mangle]
pub extern "C" fn phantom_scroll(s: Screen, state: State) -> Plan {
    // A resize can trim history before an old scroll region is updated.
    // Never turn that stale request into a rotation of unrelated lines.
    if state.count > state.capacity
        || state.head >= state.capacity
        || state.base >= state.count
        || s.cols <= 0
        || s.top < 0
        || s.bottom < s.top
        || s.bottom >= s.rows
        || s.bottom as usize >= state.count - state.base
        || (s.margins && (s.left < 0 || s.right < s.left || s.right >= s.cols))
    {
        return Plan::default();
    }

    let mut plan = Plan {
        top: state.base + s.top as usize,
        bottom: state.base + s.bottom as usize,
        base: state.base,
        display: if state.reading {
            state.display
        } else {
            state.base
        },
        ..Plan::default()
    };
    if s.margins && (s.left != 0 || s.right != s.cols - 1) {
        plan.action = COLUMNS;
        return plan;
    }

    let last = plan.bottom == state.count - 1;
    if s.top != 0 || (!last && !state.history) {
        plan.action = ROTATE;
        return plan;
    }

    // A region that begins at screen row zero adds to history even with
    // fixed rows beneath it. Reserve one slot, then rotate just that suffix.
    plan.ring = phantom_ring(state.head, state.count, state.capacity, true, 0);
    plan.trimmed = state.count == state.capacity;
    plan.advance = plan.trimmed && state.history;
    plan.action = if !last {
        plan.insert = plan.bottom + usize::from(!plan.trimmed);
        INSERT
    } else if plan.trimmed {
        RECYCLE
    } else {
        APPEND
    };
    plan.refresh = plan.advance
        && last
        && s.bottom == s.rows - 1
        && !s.margins
        && !state.reading
        && !state.selecting
        && !state.images;
    if !plan.trimmed {
        plan.base += 1;
    }
    // Keep the same text anchored while reading. On eviction the oldest
    // surviving line moves one slot closer to the start of the buffer.
    plan.display = if state.reading {
        state.display.saturating_sub(usize::from(plan.trimmed))
    } else {
        plan.base
    };
    plan
}

/// # Safety
/// Borrow count descriptors with live, immutable cell storage and a
/// disjoint writable 1024-word bitmap for all 16-bit payload codes. The
/// caller marks the active OSC 8 hyperlink before traversing either ring.
#[no_mangle]
pub unsafe extern "C" fn phantom_mark_payloads(rows: *const Cells, count: usize, bits: *mut u64) {
    let marks = unsafe { write(bits, 1024) };
    for row in unsafe { read(rows, count) } {
        for cell in unsafe { read(row.base, row.count) } {
            // SwiftTerm's protected flag ends at bit 44. Prompt metadata
            // begins at bit 61. Neither belongs to the payload identifier.
            let code = (cell >> 45) as u16;
            if code != 0 {
                marks[usize::from(code >> 6)] |= 1u64 << (code & 63);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_batch_fills_history_then_recycles_without_aliasing_the_cursor() {
        use crate::parser::PrintRun;
        let s = State {
            count: 3,
            capacity: 4,
            history: true,
            ..State::default()
        };
        let mut plans: [Feed; 5] = std::array::from_fn(|_| Feed::default());
        let mut runs = [PrintRun {
            length: 1,
            ascii: 1,
            ending: 2,
        }; 5];
        let n =
            unsafe { phantom_tail_plan(s, 5, 3, runs.as_ptr(), runs.len(), plans.as_mut_ptr()) };
        assert_eq!(n, 3);
        assert!(!plans[0].recycle && plans[1].recycle && plans[2].recycle);
        assert_eq!((plans[2].base, plans[2].ring.head), (1, 2));
        let mut data = [[0u64; 5]; 3];
        let pages = data.each_mut().map(|row| Cells {
            base: row.as_mut_ptr(),
            count: row.len(),
        });
        let input = b"a\r\nb\r\nc\r\n";
        let used = unsafe {
            phantom_tail_write(
                pages.as_ptr(),
                runs.as_ptr(),
                n,
                input.as_ptr(),
                input.len(),
                0,
                0,
            )
        };
        assert_eq!(used, input.len());
        assert_eq!(data.map(|row| (row[0] >> 2) as u8), *b"abc");
        runs[1].ascii = 0;
        assert_eq!(
            unsafe { phantom_tail_plan(s, 5, 3, runs.as_ptr(), runs.len(), plans.as_mut_ptr()) },
            1
        );
        let selecting = State {
            selecting: true,
            ..s
        };
        assert_eq!(
            unsafe {
                phantom_tail_plan(
                    selecting,
                    5,
                    3,
                    runs.as_ptr(),
                    runs.len(),
                    plans.as_mut_ptr(),
                )
            },
            0
        );
    }

    fn screen() -> Screen {
        Screen {
            x: 1,
            y: 5,
            cols: 80,
            rows: 6,
            left: 0,
            right: 79,
            top: 0,
            bottom: 5,
            margins: false,
            origin: false,
        }
    }

    fn full() -> State {
        State {
            head: 11,
            count: 12,
            capacity: 12,
            base: 6,
            display: 6,
            history: true,
            ..State::default()
        }
    }

    #[test]
    fn combined_feed_matches_full_scroll_at_every_ring_offset() {
        for capacity in 6..=20 {
            for count in 6..=capacity {
                for head in 0..capacity {
                    let state = State {
                        count,
                        capacity,
                        head,
                        base: count - 6,
                        ..full()
                    };
                    let plan = phantom_scroll(screen(), state);
                    let feed = phantom_scroll_feed(head, count, capacity, state.base, 5, 6, 0, 5);
                    assert_eq!(feed.ring, plan.ring);
                    assert_eq!(feed.base, plan.display);
                    assert_eq!(feed.recycle, plan.trimmed);
                    assert_eq!(feed.recycle, plan.refresh);
                }
            }
        }
        for (base, y, top, bottom) in [(1, 5, 0, 5), (0, 4, 0, 5), (0, 5, 1, 5), (0, 4, 0, 4)] {
            let feed = phantom_scroll_feed(0, 6, 6, base, y, 6, top, bottom);
            assert_eq!(feed.ring, Ring::default());
        }
    }

    #[test]
    fn rollover_pins_the_viewport_to_text_or_follows_the_cursor() {
        let plan = phantom_scroll(screen(), full());
        assert_eq!(plan.action, RECYCLE);
        assert_eq!(plan.ring, phantom_ring(11, 12, 12, true, 0));
        assert!(plan.trimmed && plan.advance && plan.refresh);
        assert_eq!((plan.base, plan.display), (6, 6));
        for display in 0usize..=6 {
            let held = State {
                reading: true,
                display,
                ..full()
            };
            let plan = phantom_scroll(screen(), held);
            assert_eq!(plan.display, display.saturating_sub(1));
            assert!(plan.advance && plan.trimmed && !plan.refresh);
        }
        for state in [
            State {
                selecting: true,
                ..full()
            },
            State {
                images: true,
                ..full()
            },
        ] {
            let plan = phantom_scroll(screen(), state);
            assert!(plan.trimmed && plan.advance && !plan.refresh);
        }
    }

    #[test]
    fn growing_history_only_moves_a_viewer_following_output() {
        for reading in [true, false] {
            let state = State {
                count: 9,
                base: 3,
                display: 2,
                reading,
                ..full()
            };
            let plan = phantom_scroll(screen(), state);
            assert_eq!(plan.action, APPEND);
            assert_eq!((plan.base, plan.display), (4, if reading { 2 } else { 4 }));
            assert!(!plan.advance && !plan.refresh && !plan.trimmed);
        }
    }

    #[test]
    fn footer_keeps_its_screen_position_across_growth_and_eviction() {
        for count in 6..=12 {
            for bottom in 0..5 {
                let state = State {
                    count,
                    base: count - 6,
                    ..full()
                };
                let plan = phantom_scroll(Screen { bottom, ..screen() }, state);
                assert_eq!(plan.action, INSERT);
                assert_eq!(plan.trimmed, count == 12);
                assert_eq!(plan.insert, plan.base + bottom as usize);
                assert_eq!(plan.base, (count + 1).min(12) - 6);
                assert!(!plan.refresh);
            }
        }
    }

    #[test]
    fn partial_panes_and_alternate_screen_do_not_advance_history() {
        let alternate = State {
            count: 6,
            capacity: 6,
            history: false,
            ..Default::default()
        };
        let plan = phantom_scroll(screen(), alternate);
        assert!(plan.trimmed && !plan.advance && !plan.refresh);
        assert_eq!(
            phantom_scroll(
                Screen {
                    bottom: 3,
                    ..screen()
                },
                alternate
            )
            .action,
            ROTATE
        );
        for (s, action) in [
            (Screen { top: 2, ..screen() }, ROTATE),
            (
                Screen {
                    margins: true,
                    right: 71,
                    ..screen()
                },
                COLUMNS,
            ),
            (
                Screen {
                    margins: true,
                    left: 4,
                    ..screen()
                },
                COLUMNS,
            ),
        ] {
            let plan = phantom_scroll(s, full());
            assert_eq!(plan.action, action);
            assert!(!plan.trimmed && !plan.advance && !plan.refresh);
            assert_eq!(
                (plan.top, plan.bottom, plan.base, plan.display),
                (6 + s.top as usize, 11, 6, 6)
            );
        }
    }

    #[test]
    fn stale_or_malformed_bounds_never_touch_storage() {
        for state in [
            State {
                count: 11,
                ..full()
            },
            State { head: 12, ..full() },
            State {
                base: usize::MAX,
                ..full()
            },
            State::default(),
        ] {
            assert_eq!(phantom_scroll(screen(), state).action, 0);
        }
        for s in [
            Screen {
                top: -1,
                ..screen()
            },
            Screen {
                bottom: 80,
                ..screen()
            },
            Screen {
                margins: true,
                left: 8,
                right: 4,
                ..screen()
            },
        ] {
            assert_eq!(phantom_scroll(s, full()).action, 0);
        }
    }

    #[test]
    fn mark_payloads_preserves_an_active_link_and_ignores_style_and_prompt_bits() {
        let mut a = [1u64 << 44, (5 << 61) | (65535 << 45), 1 << 45, 64 << 45];
        let mut b = [1u64 << 45, 2 << 61, 63 << 45];
        let rows = [
            Cells {
                base: a.as_mut_ptr(),
                count: a.len(),
            },
            Cells::default(),
            Cells {
                base: b.as_mut_ptr(),
                count: b.len(),
            },
        ];
        let mut bits = [0u64; 1024];
        bits[85] = 8;
        unsafe { phantom_mark_payloads(rows.as_ptr(), rows.len(), bits.as_mut_ptr()) };
        assert_eq!(bits[0], 2 | (1 << 63));
        assert_eq!(bits[1], 1);
        assert_eq!(bits[85], 8);
        assert_eq!(bits[1023], 1 << 63);
        assert_eq!(bits.iter().map(|x| x.count_ones()).sum::<u32>(), 5);
    }
}
