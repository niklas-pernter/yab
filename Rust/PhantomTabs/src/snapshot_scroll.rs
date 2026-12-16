//! A frame moved by a scroll can reuse the packed row and resolved text.
//! Plan exchanges of existing snapshot storage only. Revisions, search and
//! bidirectional layout remain attached to screen positions in SwiftTerm.
use crate::write;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SnapshotMatch {
    previous: u64,
    generation: u64,
    current: u64,
    updated: u64,
    donor: usize,
    target: usize,
}

impl SnapshotMatch {
    fn covers(&self, row: &Self) -> bool {
        self.previous != 0 && self.previous == row.current && self.generation == row.updated
    }
}

fn plan(
    rows: &mut [SnapshotMatch],
    old_first: isize,
    old_trim: isize,
    first: isize,
    trim: isize,
) -> usize {
    // When the scrollback ring fills, trimming advances the absolute origin
    // even if the viewport index stays fixed. Reading back can offset a trim.
    if old_first < 0 || old_trim < 0 || first < 0 || trim < old_trim {
        return 0;
    }
    let shift = (first as i128 - old_first as i128) + (trim as i128 - old_trim as i128);
    if shift == 0 || shift.unsigned_abs() >= rows.len() as u128 {
        return 0;
    }
    let distance = shift.unsigned_abs() as usize;
    let mut used = 0;
    for offset in 0..rows.len() - distance {
        // A donor must be exchanged before its slot becomes a target.
        let (donor, target) = if shift > 0 {
            (offset + distance, offset)
        } else {
            let target = rows.len() - 1 - offset;
            (target - distance, target)
        };
        let source = &rows[donor];
        let destination = &rows[target];
        if !source.covers(destination) || source.covers(source) || destination.covers(destination) {
            continue;
        }
        rows[used].donor = donor;
        rows[used].target = target;
        used += 1;
    }
    used
}

/// # Safety
/// Lend count exclusive initialized descriptors. No live object is read
/// through an identity, and no descriptor or identity survives the call.
#[no_mangle]
pub unsafe extern "C" fn phantom_snapshot_scroll(
    rows: *mut SnapshotMatch,
    count: usize,
    old_first: isize,
    old_trim: isize,
    first: isize,
    trim: isize,
) -> usize {
    plan(
        unsafe { write(rows, count) },
        old_first,
        old_trim,
        first,
        trim,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(previous: u64, current: u64) -> SnapshotMatch {
        SnapshotMatch {
            previous,
            current,
            generation: 19,
            updated: 19,
            ..Default::default()
        }
    }

    #[test]
    fn each_shift_reuses_exactly_its_unchanged_overlap_in_place() {
        for count in 2_isize..42 {
            for shift in -count..=count {
                let mut rows: Vec<_> = (0..count)
                    .map(|i| row((50 + i) as u64, (50 + i + shift) as u64))
                    .collect();
                let mut content: Vec<_> = rows.iter().map(|r| r.previous).collect();
                let moved = unsafe {
                    phantom_snapshot_scroll(rows.as_mut_ptr(), rows.len(), 50, 30, 50 + shift, 30)
                };
                let overlap = if shift == 0 { 0 } else { count - shift.abs() };
                assert_eq!(moved, overlap as usize);
                for op in &rows[..moved] {
                    assert_ne!(op.donor, op.target);
                    content.swap(op.donor, op.target);
                }
                for (i, r) in rows.iter().enumerate() {
                    if (50..50 + count as u64).contains(&r.current) {
                        assert_eq!(content[i], r.current);
                    }
                }
            }
        }
    }

    #[test]
    fn full_ring_trims_keep_edited_and_fixed_rows_on_native_paths() {
        let mut rows = [row(1, 2), row(2, 3), row(3, 4), row(4, 7), row(5, 5)];
        rows[1].updated += 1;
        assert_eq!(plan(&mut rows, 10, 100, 10, 101), 2);
        assert_eq!((rows[0].donor, rows[0].target), (1, 0));
        assert_eq!((rows[1].donor, rows[1].target), (3, 2));
        // Scrolled back one row during a one-row trim, or history reset.
        assert_eq!(plan(&mut rows, 10, 100, 9, 101), 0);
        assert_eq!(plan(&mut rows, 10, 100, 12, 99), 0);
        assert_eq!(plan(&mut rows, 0, 0, isize::MAX, isize::MAX), 0);
    }
}
