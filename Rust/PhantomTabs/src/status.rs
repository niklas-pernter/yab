//! OSC 7501 record index. SwiftTerm keeps the actual values and publishes
//! copy-on-write snapshots. Only validated IDs and flags live here.
use super::{read, terminals::status_priority, vt::valid_id};
use std::{collections::HashMap, sync::Arc};

const MAX_RECORDS: usize = 256;

struct Entry {
    id: Arc<[u8]>,
    slot: usize,
    state: u8,
    named: bool,
}

#[derive(Default)]
pub struct Reports {
    rows: Vec<Entry>,
    leader: Option<usize>,
    // Slot IDs stay stable across progress updates. Moving a row changes
    // only small offsets, never the hash of every sibling that shifted.
    slots: HashMap<Arc<[u8]>, usize>,
    offsets: Vec<usize>,
    removed: Vec<u16>,
    bindings: Vec<Binding>,
}

#[derive(Debug, PartialEq)]
#[repr(C)]
pub struct Binding {
    row: u16,
    provider: i16,
}

#[derive(Default)]
#[repr(C)]
pub struct Edit {
    removed: *const u16,
    removals: usize,
    bindings: *const Binding,
    changes: usize,
    leader: isize,
    accepted: bool,
}

// Match a path component, so clearing job/1 leaves job/10 intact.
fn below(id: &[u8], parent: &[u8]) -> bool {
    parent.is_empty()
        || id
            .strip_prefix(parent)
            .is_some_and(|rest| rest.starts_with(b"/"))
}

fn parent(id: &[u8]) -> &[u8] {
    id.iter()
        .rposition(|&b| b == b'/')
        .map_or(&[], |end| &id[..end])
}

impl Reports {
    fn begin(&mut self) {
        self.removed.clear();
        self.bindings.clear();
    }

    fn edit(&self) -> Edit {
        Edit {
            removed: self.removed.as_ptr(),
            removals: self.removed.len(),
            bindings: self.bindings.as_ptr(),
            changes: self.bindings.len(),
            leader: self.leader.map_or(-1, |i| i as isize),
            accepted: true,
        }
    }

    fn find(&self, id: &[u8]) -> Option<usize> {
        self.slots.get(id).map(|&slot| self.offsets[slot])
    }

    fn provider(&self, mut id: &[u8]) -> Option<usize> {
        while !id.is_empty() {
            id = parent(id);
            if let Some(at) = self.find(id).filter(|&at| self.rows[at].named) {
                return Some(at);
            }
        }
        None
    }

    // Providers can come after their children in publication order.
    fn resolve(&mut self, affected: impl Fn(&[u8]) -> bool) {
        for (i, row) in self.rows.iter().enumerate() {
            if row.named || !affected(&row.id) {
                continue;
            }
            let provider = self.provider(&row.id).map_or(-1, |at| at as i16);
            self.bindings.push(Binding {
                row: i as u16,
                provider,
            });
        }
    }

    fn rank(&mut self) {
        self.leader = self
            .rows
            .iter()
            .enumerate()
            .min_by_key(|(_, r)| status_priority(r.state))
            .map(|(i, _)| i);
    }

    fn replace(&mut self, id: &[u8], state: u8, named: bool) -> Edit {
        self.begin();
        if status_priority(state) == 5 || (!id.is_empty() && !valid_id(id)) {
            return Edit::default();
        }
        let index = self
            .find(id)
            .or_else(|| (self.rows.len() == MAX_RECORDS).then_some(0));
        let mut evicted = None;
        let mut changed_name = named;
        let (key, slot) = if let Some(i) = index {
            self.removed.push(i as u16);
            let old = self.rows.remove(i);
            for (at, row) in self.rows.iter().enumerate().skip(i) {
                self.offsets[row.slot] = at;
            }
            if &*old.id == id {
                changed_name |= old.named;
                (old.id, old.slot)
            } else {
                self.slots.remove(&old.id);
                if old.named {
                    evicted = Some(old.id);
                }
                let key: Arc<[u8]> = id.into();
                self.slots.insert(key.clone(), old.slot);
                (key, old.slot)
            }
        } else {
            let slot = self.rows.len();
            self.offsets.push(slot);
            let key: Arc<[u8]> = id.into();
            self.slots.insert(key.clone(), slot);
            (key, slot)
        };
        self.offsets[slot] = self.rows.len();
        self.rows.push(Entry {
            id: key,
            slot,
            state,
            named,
        });
        // A replacement goes last, including in ties. Reconsider its
        // siblings only if the old leader was removed.
        match (self.leader, index) {
            (Some(best), Some(i)) if best == i => self.rank(),
            (Some(best), _) => {
                let at = best - usize::from(index.is_some_and(|i| i < best));
                self.leader = Some(
                    if status_priority(state) < status_priority(self.rows[at].state) {
                        self.rows.len() - 1
                    } else {
                        at
                    },
                );
            }
            (None, _) => self.leader = Some(0),
        }
        if !named {
            if let Some(at) = self.provider(id) {
                self.bindings.push(Binding {
                    row: (self.rows.len() - 1) as u16,
                    provider: at as i16,
                });
            }
        }
        if changed_name || evicted.is_some() {
            self.resolve(|key| {
                key != id
                    && ((changed_name && below(key, id))
                        || evicted.as_deref().is_some_and(|old| below(key, old)))
            });
        }
        self.edit()
    }

    fn clear(&mut self, id: &[u8], exiting: bool) -> Edit {
        self.begin();
        if !exiting && !id.is_empty() && !valid_id(id) {
            return Edit::default();
        }
        let mut index = 0;
        let mut lost_provider = false;
        self.rows.retain(|r| {
            let remove = if exiting {
                matches!(r.state, 1 | 2)
            } else {
                &*r.id == id || below(&r.id, id)
            };
            if remove {
                self.removed.push(index);
                lost_provider |= r.named;
            }
            index += 1;
            !remove
        });
        self.removed.reverse();
        if !self.removed.is_empty() {
            self.rank();
            self.slots.clear();
            self.offsets.clear();
            for (i, row) in self.rows.iter_mut().enumerate() {
                row.slot = i;
                self.offsets.push(i);
                self.slots.insert(row.id.clone(), i);
            }
        }
        // Clearing a subtree takes every dependent with it. A process
        // exit keeps completed records even when their parent was active.
        if exiting && lost_provider {
            self.resolve(|_| true);
        }
        self.edit()
    }
}

#[no_mangle]
pub extern "C" fn phantom_reports_new() -> *mut Reports {
    Box::into_raw(Box::<Reports>::default())
}

/// # Safety
/// Lend length bytes and a live index. Negative means the record is absent.
#[no_mangle]
pub unsafe extern "C" fn phantom_reports_find(
    store: &Reports,
    id: *const u8,
    length: usize,
) -> isize {
    store
        .find(unsafe { read(id, length) })
        .map_or(-1, |at| at as isize)
}

/// # Safety
/// Release an owned index once, after its last edit has been consumed.
#[no_mangle]
pub unsafe extern "C" fn phantom_reports_free(store: *mut Reports) {
    if !store.is_null() {
        drop(unsafe { Box::from_raw(store) });
    }
}

/// # Safety
/// Exclusively borrow the live index and lend length readable ID bytes.
/// Consume the returned edit before mutating or freeing the index.
#[no_mangle]
pub unsafe extern "C" fn phantom_reports_replace(
    store: *mut Reports,
    id: *const u8,
    length: usize,
    state: u8,
    named: bool,
) -> Edit {
    unsafe { (&mut *store).replace(read(id, length), state, named) }
}

/// # Safety
/// Same ownership and input requirements as phantom_reports_replace.
#[no_mangle]
pub unsafe extern "C" fn phantom_reports_clear(
    store: *mut Reports,
    id: *const u8,
    length: usize,
    exiting: bool,
) -> Edit {
    unsafe { (&mut *store).clear(read(id, length), exiting) }
}

// Swift's Unicode tables classify non-ASCII scalars, including invisible
// direction marks. Keep combining marks, internal spaces and later symbols.
pub(super) fn clean_title(
    input: &str,
    classify: impl Fn(u32) -> u8,
    mut append: impl FnMut(&[u8]),
) {
    let mut used = 0;
    let mut start = 0;
    for (at, ch) in input.char_indices() {
        let kind = match ch {
            '\0'..='\u{1f}' | '\u{7f}' => 1,
            ' ' => 2,
            _ if ch.is_ascii() => 0,
            _ => classify(ch as u32),
        };
        if kind == 1 || (kind == 2 && used == 0 && at == start) {
            let kept = at - start;
            if kept != 0 {
                append(&input.as_bytes()[start..at]);
            }
            used += kept;
            start = at + ch.len_utf8();
        }
    }
    if start < input.len() {
        append(&input.as_bytes()[start..]);
    }
}

/// # Safety
/// Lend size bytes and an equally large disjoint writable buffer. The
/// callback is synchronous. Neither the title nor the result is retained.
#[no_mangle]
pub unsafe extern "C" fn phantom_clean_title(
    input: *const u8,
    size: usize,
    output: *mut u8,
    classify: extern "C" fn(u32) -> u8,
) -> usize {
    let Ok(input) = std::str::from_utf8(unsafe { read(input, size) }) else {
        return 0;
    };
    let mut written = 0;
    clean_title(
        input,
        |scalar| classify(scalar),
        |part| {
            // Swift provides uninitialized String storage. Write each kept run
            // exactly once, without forming a reference to uninitialized bytes.
            unsafe {
                std::ptr::copy_nonoverlapping(part.as_ptr(), output.add(written), part.len())
            };
            written += part.len();
        },
    );
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    struct Snapshot {
        id: String,
        active: bool,
        app: Option<usize>,
        effective: Option<usize>,
    }

    // Apply only the edits visible to the host. Compare every intermediate
    // publication with a full rebuild, including old snapshots after moves.
    fn apply(edit: Edit, snapshots: &mut Vec<Snapshot>, replacement: Option<Snapshot>) {
        assert!(edit.accepted);
        for &i in unsafe { read(edit.removed, edit.removals) } {
            snapshots.remove(i as usize);
        }
        if let Some(row) = replacement {
            snapshots.push(row);
        }
        for b in unsafe { read(edit.bindings, edit.changes) } {
            let value = if b.provider < 0 {
                None
            } else {
                snapshots[b.provider as usize].app
            };
            snapshots[b.row as usize].effective = value;
        }
    }

    fn refresh(snapshots: &mut [Snapshot]) {
        let names: HashMap<_, _> = snapshots
            .iter()
            .filter_map(|r| r.app.map(|app| (r.id.clone(), app)))
            .collect();
        for row in snapshots {
            let mut key = row.id.as_str();
            row.effective = loop {
                if let Some(app) = names.get(key) {
                    break Some(*app);
                }
                if key.is_empty() {
                    break None;
                }
                key = key.rsplit_once('/').map_or("", |(head, _)| head);
            };
        }
    }

    #[test]
    fn incremental_bindings_match_rebuilding_the_tree() {
        let mut store = Reports::default();
        let mut expected: Vec<Snapshot> = vec![];
        let mut published = Vec::new();
        let mut seed = 23717_u64;
        for step in 0..3200 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let branch = (seed >> 24) % 20;
            let id = if step == 0 || step % 91 == 0 {
                String::new()
            } else if step < 360 {
                format!("job/{step}")
            } else if step % 13 == 0 {
                format!("job/{branch}")
            } else if step % 67 == 0 {
                "job".to_owned()
            } else {
                format!("job/{branch}/{}", seed % 23)
            };
            if step > 360 && step % 101 == 0 {
                expected.retain(|s| !s.active);
                let edit = store.clear(&[], true);
                apply(edit, &mut published, None);
            } else if step > 360 && step % 17 == 0 {
                expected.retain(|s| {
                    !id.is_empty() && s.id != id && !s.id.starts_with(&format!("{id}/"))
                });
                let edit = store.clear(id.as_bytes(), false);
                apply(edit, &mut published, None);
            } else {
                let active = (seed >> 11).is_multiple_of(5);
                let app = ((seed >> 17).is_multiple_of(5) || step == 0).then_some(step);
                let row = Snapshot {
                    id,
                    active,
                    app,
                    effective: app,
                };
                expected.retain(|s| s.id != row.id);
                if expected.len() == MAX_RECORDS {
                    expected.remove(0);
                }
                expected.push(row.clone());
                let edit =
                    store.replace(row.id.as_bytes(), if active { 2 } else { 3 }, app.is_some());
                apply(edit, &mut published, Some(row));
            }
            refresh(&mut expected);
            assert_eq!(store.slots.len(), expected.len());
            for (at, row) in expected.iter().enumerate() {
                assert_eq!(store.find(row.id.as_bytes()), Some(at));
            }
            assert_eq!(published, expected, "publication {step}");
        }
    }

    #[test]
    fn leader_matches_the_published_order_for_replacements_and_evictions() {
        let mut r = Reports::default();
        for i in 0..1600 {
            let id = format!("job/{}", (i * 17) % 317);
            let edit = if i % 101 == 99 {
                r.clear(b"job/15", false)
            } else if i % 389 == 388 {
                r.clear(b"", true)
            } else {
                r.replace(id.as_bytes(), (i % 5 + 1) as u8, false)
            };
            let states: Vec<_> = r.rows.iter().map(|row| row.state).collect();
            let expected = unsafe { crate::terminals::phantom_lead(states.as_ptr(), states.len()) };
            assert_eq!(
                edit.leader,
                if expected == states.len() {
                    -1
                } else {
                    expected as isize
                }
            );
        }
    }

    #[test]
    fn invalid_ids_do_not_evict_clear_or_select_the_root() {
        let mut store = Reports::default();
        store.replace(b"", 3, true);
        store.replace(b"job/a", 3, false);
        for bad in [
            b"/".as_slice(),
            b"job//a",
            b"job/",
            b"bad\n",
            b"\xff",
            &[b'a'; 129],
        ] {
            assert!(!store.replace(bad, 2, true).accepted);
            assert!(!store.clear(bad, false).accepted);
            assert_eq!(store.rows.len(), 2);
        }
        assert_eq!(store.clear(b"", false).removals, 2);
        assert_eq!(store.removed, [1, 0]);
        assert_eq!(store.clear(b"", false).removals, 0);
    }

    #[test]
    fn strip_invisible_scalars_and_only_leading_symbols() {
        for (raw, want) in [
            (" \0 \t", ""),
            ("⠋ \u{202e}⠹ 🚀 run\n 🚀", "run 🚀"),
            ("x \n y\0", "x  y"),
            ("\u{7f}  test", "test"),
            ("e\u{301}⠇中文", "e\u{301}⠇中文"),
        ] {
            let mut got = vec![];
            clean_title(
                raw,
                |c| match char::from_u32(c).unwrap() {
                    '\u{202e}' => 1,
                    '🚀' | '⠋' | '⠹' | '⠇' => 2,
                    _ => 0,
                },
                |part| got.extend_from_slice(part),
            );
            assert_eq!(got, want.as_bytes());
        }
    }
}
