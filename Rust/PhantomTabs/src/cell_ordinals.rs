//! A glyph index is a UTF-16 offset. Combining sequences, surrogate pairs and
//! variation selectors share their first unit's terminal cell. Build one
//! rank index per 64 units so lookups need one load and a population count.
use crate::{read, write};
use std::mem::MaybeUninit;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Continuation {
    start: usize,
    count: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct OrdinalBlock {
    before: usize,
    continuations: u64,
}

fn index(
    units: usize,
    mut ranges: &[Continuation],
    blocks: &mut [MaybeUninit<OrdinalBlock>],
) -> bool {
    if blocks.len() != units.div_ceil(64) {
        return false;
    }
    // Every range needs its own leading unit. Validate the entire stream
    // before initializing the first output slot.
    let mut end = 0;
    for span in ranges {
        if span.start <= end
            || span.start >= units
            || span.count == 0
            || span.count > units - span.start
        {
            return false;
        }
        end = span.start + span.count;
    }

    let mut before = 0;
    for (i, block) in blocks.iter_mut().enumerate() {
        let start = i * 64;
        let end = start.saturating_add(64).min(units);
        let mut continuations = 0;
        while let Some(span) = ranges.first() {
            if span.start >= end {
                break;
            }
            let limit = span.start + span.count;
            let first = span.start.saturating_sub(start);
            let last = limit.min(end) - start;
            continuations |= (u64::MAX << first) & (u64::MAX >> (64 - last));
            if limit > end {
                break;
            }
            ranges = &ranges[1..];
        }
        block.write(OrdinalBlock {
            before,
            continuations,
        });
        before += (end - start) - continuations.count_ones() as usize;
    }
    true
}

/// # Safety
/// Lend count initialized continuation ranges and capacity disjoint writable
/// blocks. True means every output block has been initialized.
#[no_mangle]
pub unsafe extern "C" fn phantom_cell_ordinals(
    units: usize,
    ranges: *const Continuation,
    count: usize,
    blocks: *mut MaybeUninit<OrdinalBlock>,
    capacity: usize,
) -> bool {
    index(units, unsafe { read(ranges, count) }, unsafe {
        write(blocks, capacity)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compare(lengths: &[usize]) {
        let mut expected = vec![];
        let mut spans = vec![];
        for (cell, &length) in lengths.iter().enumerate() {
            if length > 1 {
                spans.push(Continuation {
                    start: expected.len() + 1,
                    count: length - 1,
                });
            }
            expected.extend(std::iter::repeat_n(cell, length));
        }
        let mut blocks = vec![MaybeUninit::uninit(); expected.len().div_ceil(64)];
        assert!(unsafe {
            phantom_cell_ordinals(
                expected.len(),
                spans.as_ptr(),
                spans.len(),
                blocks.as_mut_ptr(),
                blocks.len(),
            )
        });
        for (i, cell) in expected.into_iter().enumerate() {
            let block = unsafe { blocks[i / 64].assume_init() };
            let mask = u64::MAX >> (63 - (i % 64));
            let value = block.before + i % 64 - (block.continuations & mask).count_ones() as usize;
            assert_eq!(value, cell, "UTF-16 index {i}");
        }
    }

    #[test]
    fn combining_and_surrogate_sequences_cross_word_boundaries() {
        for plain in 0..130 {
            let mut lengths = vec![1; plain];
            lengths.extend([2, 3, 1, 5, 7, 1, 2, 1, 65, 128, 134, 1]);
            compare(&lengths);
        }
        compare(&[1; 64]);
        compare(&[2; 128]);
        compare(&[]);
    }

    #[test]
    fn inconsistent_ranges_are_rejected_before_the_first_output() {
        let mut blocks = [MaybeUninit::new(OrdinalBlock {
            before: 123,
            continuations: 0,
        })];
        let span = |start, count| Continuation { start, count };
        assert!(!index(65, &[], &mut blocks));
        for ranges in [
            vec![span(0, 1)],
            vec![span(1, 0)],
            vec![span(1, 2), span(3, 2)],
            vec![span(3, 2), span(2, 1)],
            vec![span(3, usize::MAX)],
            vec![span(usize::MAX, 3)],
            vec![span(63, 2)],
        ] {
            assert!(!index(64, &ranges, &mut blocks));
            assert_eq!(unsafe { blocks[0].assume_init() }.before, 123);
        }
    }
}
