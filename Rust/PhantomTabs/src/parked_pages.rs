//! A sidebar page is prewarmed before a swipe and checked again when it
//! slides into view. Keep a page-local snapshot, with no live tab handles.
use super::{browser::IdWrapper, read, Pair};

#[repr(C)]
#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub struct Cell {
    id: [u8; 16],
    nest: [u8; 16],
    // Identity tokens only. The host may replace a tab or folder with the
    // same UUID, and bound cells must then be checked again.
    object: usize,
    folder: usize,
    pinned: bool,
    kept: bool,
    open: bool,
}

pub struct Page {
    cells: Box<[Cell]>,
    resident: usize,
    pairs: Box<[Pair]>,
    active: Option<[u8; 16]>,
    front: usize,
}

impl Page {
    fn matches(
        &self,
        cells: &[Cell],
        resident: usize,
        pairs: &[Pair],
        active: Option<[u8; 16]>,
    ) -> bool {
        // Travellers are displayed after residents, but split mates can
        // only be resolved inside the resident part of the row.
        self.resident == resident
            && self.active == active
            && self.pairs.len() == pairs.len()
            && self
                .pairs
                .iter()
                .zip(pairs)
                .all(|(a, b)| a.first == b.first && a.second == b.second)
            && self.cells.as_ref() == cells
    }
}

fn probe(
    previous: Option<&Page>,
    cells: &[Cell],
    resident: usize,
    pairs: &[Pair],
    active: Option<[u8; 16]>,
) -> (Option<Box<Page>>, usize) {
    if let Some(page) = previous {
        if page.matches(cells, resident, pairs, active) {
            return (None, page.front);
        }
    }
    // The extension plate uses the first matching object, including a
    // traveller when its resident tab is absent. Never start an extension.
    let front = active
        .and_then(|id| cells.iter().position(|cell| cell.id == id))
        .unwrap_or(cells.len());
    let page = Page {
        cells: cells.into(),
        resident,
        pairs: pairs.into(),
        active,
        front,
    };
    (Some(Box::new(page)), front)
}

#[repr(C)]
pub struct Probe {
    replacement: *mut Page,
    front: usize,
}

/// # Safety
/// Borrow a live previous page or null and the indicated readable slices.
/// On a hit the replacement is null. The caller owns any new page.
#[no_mangle]
pub unsafe extern "C" fn phantom_parked_probe(
    previous: *const Page,
    cells: *const Cell,
    count: usize,
    resident: usize,
    pairs: *const Pair,
    pair_count: usize,
    active: IdWrapper,
    selected: bool,
) -> Probe {
    let (replacement, front) = probe(
        unsafe { previous.as_ref() },
        unsafe { read(cells, count) },
        resident,
        unsafe { read(pairs, pair_count) },
        selected.then_some(active.bytes),
    );
    Probe {
        replacement: replacement.map_or(std::ptr::null_mut(), Box::into_raw),
        front,
    }
}

/// # Safety
/// Release an owned replacement exactly once, after all probes finish.
#[no_mangle]
pub unsafe extern "C" fn phantom_parked_free(page: *mut Page) {
    if !page.is_null() {
        drop(unsafe { Box::from_raw(page) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_cells_invalidate_even_when_uuid_prefixes_match() {
        let original = Cell {
            id: [1; 16],
            nest: [2; 16],
            object: 4,
            folder: 2,
            ..Default::default()
        };
        let (page, _) = probe(None, &[original], 1, &[], None);
        let previous = page.as_deref();
        assert!(probe(previous, &[original], 1, &[], None).0.is_none());
        let mut changes = [original; 7];
        changes[0].id[15] = 3;
        changes[1].nest[15] = 4;
        changes[2].folder = 7;
        changes[3].object = 1;
        changes[4].kept = true;
        changes[5].open = true;
        changes[6].pinned = true;
        for cell in changes {
            assert!(probe(previous, &[cell], 1, &[], None).0.is_some());
        }
    }

    #[test]
    fn moves_and_repairing_splits_invalidate_but_keep_first_active() {
        let cells = [1, 2, 2, 3].map(|id| Cell {
            id: [id; 16],
            ..Default::default()
        });
        let pairs = [Pair {
            first: [1; 16],
            second: [2; 16],
        }];
        let active = Some([2; 16]);
        let (page, first) = probe(None, &cells, 2, &pairs, active);
        assert_eq!(first, 1);
        let previous = page.as_deref();
        let hit = probe(previous, &cells, 2, &pairs, active);
        assert!(hit.0.is_none());
        assert_eq!(hit.1, first);
        assert!(probe(previous, &cells, 1, &pairs, active).0.is_some());
        let reversed = [Pair {
            first: [2; 16],
            second: [1; 16],
        }];
        assert!(probe(previous, &cells, 2, &reversed, active).0.is_some());
        assert_eq!(probe(previous, &cells, 2, &pairs, Some([3; 16])).1, 3);
        assert_eq!(probe(previous, &cells, 2, &pairs, None).1, 4);
        assert_eq!(probe(previous, &cells, 2, &pairs, Some([5; 16])).1, 4);
        assert_eq!(probe(previous, &[], 0, &[], None).1, 0);
    }
}
