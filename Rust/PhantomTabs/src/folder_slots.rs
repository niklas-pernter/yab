//! Drawn slots in both the current and proposed row during a drag.
//! Keys are local dense indices assigned with Swift string equality.
use super::{read, write, Pair};
use std::collections::HashMap;

const NONE: usize = usize::MAX;
type Id = [u8; 16];

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Span {
    start: usize,
    count: usize,
}

impl Span {
    fn get(self, paths: &[usize]) -> Option<&[usize]> {
        paths.get(self.start..self.start.checked_add(self.count)?)
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Tab {
    id: Id,
    path: Span,
    today: Span,
    run: usize,
    slot: usize,
    kept: bool,
    shown: bool,
    more: bool,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Folder {
    ahead: Span,
    tail: Span,
    slot: usize,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Plan {
    block: Span,
    today: Span,
    line: usize,
    new_tab: usize,
    line_rows: usize,
}

struct Cursor<'a> {
    folders: &'a mut [Folder],
    paths: &'a [usize],
    next: usize,
}

impl Cursor<'_> {
    fn append(&mut self, span: Span) -> Option<()> {
        for &key in span.get(self.paths)? {
            self.folders.get_mut(key)?.slot = self.next;
            self.next += 1;
        }
        Some(())
    }

    fn divider(&mut self, plan: Plan, lined: bool) -> Option<()> {
        self.append(plan.block)?;
        if lined {
            self.folders.get_mut(plan.line)?.slot = self.next;
            self.folders.get_mut(plan.new_tab)?.slot = self.next.checked_add(1)?;
            self.next = self.next.checked_add(plan.line_rows)?;
        } else {
            // With no Today section, New Tab and the first Today folder
            // would occupy the same slot. Only the former is present.
            self.folders.get_mut(plan.new_tab)?.slot = self.next;
        }
        Some(())
    }
}

#[derive(Default)]
struct Side {
    share_with: Option<Id>,
    drawn: Option<usize>,
}

fn slots(
    row: &mut [Tab],
    folders: &mut [Folder],
    paths: &[usize],
    pairs: &[Pair],
    plan: Plan,
) -> Option<()> {
    let mut sides = HashMap::<Id, Side>::with_capacity(pairs.len() * 2);
    // Match the first pair containing an ID, including malformed input.
    for pair in pairs {
        sides.entry(pair.first).or_insert_with(|| Side {
            share_with: (pair.first == pair.second).then_some(pair.first),
            drawn: None,
        });
        sides.entry(pair.second).or_insert(Side {
            share_with: Some(pair.first),
            drawn: None,
        });
    }
    let mut ends = vec![NONE; folders.len()];
    for (index, tab) in row.iter().enumerate() {
        for &key in tab.path.get(paths)? {
            *ends.get_mut(key)? = index;
        }
    }
    for folder in folders.iter_mut() {
        folder.slot = NONE;
    }
    let mut cursor = Cursor {
        folders,
        paths,
        next: 0,
    };
    let mut lined = false;
    for (index, tab) in row.iter_mut().enumerate() {
        if !tab.kept {
            if !lined {
                cursor.divider(plan, true)?;
                lined = true;
            }
            cursor.append(tab.today)?;
        } else if tab.run != NONE {
            // A standing empty folder comes before the first member only.
            let ahead = std::mem::take(&mut cursor.folders.get_mut(tab.run)?.ahead);
            cursor.append(ahead)?;
        }

        let path = tab.path.get(paths)?;
        for &key in path {
            let folder = cursor.folders.get_mut(key)?;
            if folder.slot == NONE {
                folder.slot = cursor.next;
                cursor.next += 1;
            }
        }
        // The second half shares the first's slot even when intervening
        // rows separate them during a drag. It can still end a folder run.
        let shared = sides
            .get(&tab.id)
            .and_then(|s| s.share_with)
            .and_then(|first| sides.get(&first)?.drawn);
        tab.slot = shared.unwrap_or(cursor.next);
        if let Some(side) = sides.get_mut(&tab.id) {
            side.drawn = Some(tab.slot);
        }
        cursor.next += usize::from(tab.shown && shared.is_none()) + usize::from(tab.more);
        for &key in path.iter().rev() {
            if ends[key] == index {
                cursor.append(cursor.folders[key].tail)?;
            }
        }
    }
    if !lined {
        cursor.divider(plan, plan.today.count > 0)?;
    }
    cursor.append(plan.today)
}

/// # Safety
/// Lend initialized exclusive row and folder buffers, and disjoint readable
/// path and pair buffers. Discard outputs if any range or key is invalid.
#[no_mangle]
pub unsafe extern "C" fn phantom_folder_slots(
    row: *mut Tab,
    count: usize,
    folders: *mut Folder,
    nfolders: usize,
    paths: *const usize,
    length: usize,
    pairs: *const Pair,
    pair_count: usize,
    plan: Plan,
) -> bool {
    slots(
        unsafe { write(row, count) },
        unsafe { write(folders, nfolders) },
        unsafe { read(paths, length) },
        unsafe { read(pairs, pair_count) },
        plan,
    )
    .is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: usize) -> Span {
        Span { start, count: 1 }
    }

    fn base() -> Plan {
        Plan {
            line: 0,
            new_tab: 1,
            line_rows: 2,
            ..Default::default()
        }
    }

    #[test]
    fn nested_split_trails_and_more_have_stable_drawn_slots() {
        let paths = [2, 3, 4, 5, 6, 7, 8, 9, 10];
        let mut folders = [Folder::default(); 11];
        folders[2].ahead = span(2);
        folders[3].tail = span(3);
        folders[2].tail = span(4);
        let plan = Plan {
            block: span(5),
            today: span(7),
            ..base()
        };
        let mut row = [0u8, 1, 2, 3, 4].map(|i| Tab {
            id: [i; 16],
            path: if i < 2 {
                Span { start: 0, count: 2 }
            } else {
                Span::default()
            },
            run: if i < 2 { 2 } else { NONE },
            shown: i != 2,
            kept: i < 3,
            ..Default::default()
        });
        row[3].today = span(6);
        row[3].path = span(8);
        row[3].more = true;
        let pairs = [Pair {
            first: [0; 16],
            second: [1; 16],
        }];
        slots(&mut row, &mut folders, &paths, &pairs, plan).unwrap();
        assert_eq!(row.map(|t| t.slot), [3, 3, 6, 11, 13]);
        assert_eq!(folders.map(|f| f.slot), [7, 8, 1, 2, 0, 4, 5, 6, 9, 14, 10]);
    }

    #[test]
    fn only_kept_shows_new_tab_without_a_line_unless_today_has_an_empty_folder() {
        let mut folders = [Folder::default(); 4];
        let mut row = [Tab {
            kept: true,
            shown: true,
            run: NONE,
            ..Default::default()
        }];
        let mut plan = Plan {
            block: span(0),
            ..base()
        };
        slots(&mut row, &mut folders, &[2, 3], &[], plan).unwrap();
        assert_eq!(folders.map(|f| f.slot), [NONE, 2, 1, NONE]);
        plan.today = span(1);
        slots(&mut row, &mut folders, &[2, 3], &[], plan).unwrap();
        assert_eq!(folders.map(|f| f.slot), [2, 3, 1, 4]);
        row[0].path = span(2);
        assert!(slots(&mut row, &mut folders, &[2, 3], &[], plan).is_none());
    }

    #[test]
    fn pairs_can_be_separated_or_reversed_in_the_proposed_row() {
        let mut folders = [Folder::default(); 2];
        let mut row = [1u8, 0, 2].map(|id| Tab {
            id: [id; 16],
            run: NONE,
            kept: true,
            shown: true,
            ..Default::default()
        });
        let pairs = [Pair {
            first: [1; 16],
            second: [2; 16],
        }];
        slots(&mut row, &mut folders, &[], &pairs, base()).unwrap();
        assert_eq!(row.map(|r| r.slot), [0, 1, 0]);
        row.reverse();
        slots(&mut row, &mut folders, &[], &pairs, base()).unwrap();
        assert_eq!(row.map(|r| r.slot), [0, 1, 2]);
    }
}
