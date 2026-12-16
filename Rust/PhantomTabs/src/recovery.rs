//! File inventory and identity policy only. The host retains its serialized
//! disk queue, atomic writes, access checks and quarantine ownership.
use super::{read, write};
use std::collections::{HashMap, HashSet};

#[repr(C)]
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Id {
    bytes: [u8; 16],
}

impl Id {
    fn parse(text: &[u8]) -> Option<Self> {
        if text.len() != 36 {
            return None;
        }
        let mut id = Self::default();
        let mut cursor = 0;
        for (i, dst) in id.bytes.iter_mut().enumerate() {
            if matches!(i, 4 | 6 | 8 | 10) {
                if text[cursor] != b'-' {
                    return None;
                }
                cursor += 1;
            }
            let high = (text[cursor] as char).to_digit(16)?;
            let low = (text[cursor + 1] as char).to_digit(16)?;
            *dst = ((high << 4) | low) as u8;
            cursor += 2;
        }
        Some(id)
    }

    fn put(self, dest: &mut [u8]) {
        const HEX: &[u8] = b"0123456789ABCDEF";
        let mut cursor = 0;
        for (i, byte) in self.bytes.iter().enumerate() {
            if matches!(i, 4 | 6 | 8 | 10) {
                dest[cursor] = b'-';
                cursor += 1;
            }
            dest[cursor] = HEX[(byte >> 4) as usize];
            dest[cursor + 1] = HEX[(byte & 15) as usize];
            cursor += 2;
        }
    }
}

const BASE: &[u8] = b"session";
const WINDOW: &[u8] = b"-window-";
const EXT: &[u8] = b".json";

/// # Safety
/// Supply capacity writable bytes. Returns zero when the name does not fit.
#[no_mangle]
pub unsafe extern "C" fn phantom_session_name(
    space: Id,
    first: Id,
    window: Id,
    has_window: bool,
    out: *mut u8,
    capacity: usize,
) -> usize {
    let len = BASE.len()
        + if has_window { WINDOW.len() + 36 } else { 0 }
        + if space != first { 37 } else { 0 }
        + EXT.len();
    if capacity < len {
        return 0;
    }
    // Swift lends uninitialized String storage. Form a byte slice only
    // over initialized memory and publish exactly the completed prefix.
    let mut name = [0u8; 93];
    let buf = &mut name[..len];
    buf[..BASE.len()].copy_from_slice(BASE);
    let mut at = BASE.len();
    if has_window {
        buf[at..at + WINDOW.len()].copy_from_slice(WINDOW);
        at += WINDOW.len();
        window.put(&mut buf[at..]);
        at += 36;
    }
    if space != first {
        buf[at] = b'-';
        space.put(&mut buf[at + 1..]);
        at += 37;
    }
    buf[at..].copy_from_slice(EXT);
    unsafe { std::ptr::copy_nonoverlapping(buf.as_ptr(), out, len) };
    len
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct File {
    slot: usize,
    id: Id,
}

// Never match a backup merely because it ends with the target space ID.
fn candidate(name: &[u8], mode: u8, first: Id, target: Id) -> Option<Id> {
    let core = name.strip_prefix(BASE)?.strip_suffix(EXT)?;
    match mode {
        0 if core.is_empty() => Some(first),
        0 | 1 => Id::parse(core.strip_prefix(b"-")?),
        2 if target != first => {
            let ids = core.strip_prefix(WINDOW)?;
            if ids.len() != 73 || ids[36] != b'-' {
                return None;
            }
            Id::parse(&ids[..36])?;
            let suffix = &ids[37..];
            if suffix.iter().any(u8::is_ascii_lowercase) {
                return None;
            }
            (Id::parse(suffix)? == target).then_some(target)
        }
        _ => None,
    }
}

/// # Safety
/// Borrow bytes of concatenated names, count exclusive end offsets and
/// count disjoint output slots. A duplicate spelling remains a candidate
/// until the host has verified that an earlier file for the ID is healthy.
#[no_mangle]
pub unsafe extern "C" fn phantom_session_files(
    names: *const u8,
    bytes: usize,
    ends: *const usize,
    count: usize,
    mode: u8,
    first: Id,
    target: Id,
    out: *mut File,
) -> usize {
    let data = unsafe { read(names, bytes) };
    let ends = unsafe { read(ends, count) };
    let out = unsafe { write(out, count) };
    let mut n = 0;
    let mut start = 0;
    for (slot, &end) in ends.iter().enumerate() {
        let Some(name) = data.get(start..end) else {
            return 0;
        };
        if let Some(id) = candidate(name, mode, first, target) {
            out[n] = File { slot, id };
            n += 1;
        }
        start = end;
    }
    if start != bytes {
        return 0;
    }
    if mode == 0 {
        out[..n].sort_unstable_by_key(|file| {
            let start = if file.slot == 0 {
                0
            } else {
                ends[file.slot - 1]
            };
            (&data[start..ends[file.slot]], file.slot)
        });
    }
    n
}

/// # Safety
/// Lend count space IDs and nexcluded excluded IDs. Supply count independent output slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_space_slots(
    ids: *const Id,
    count: usize,
    excluded: *const Id,
    nexcluded: usize,
    order: *mut usize,
) -> usize {
    let ids = unsafe { read(ids, count) };
    let excluded = unsafe { read(excluded, nexcluded) };
    let out = unsafe { write(order, count) };
    let mut seen = HashSet::with_capacity(count.saturating_add(nexcluded));
    seen.extend(excluded.iter().copied());
    let mut n = 0;
    for (i, id) in ids.iter().enumerate() {
        if seen.insert(*id) {
            out[n] = i;
            n += 1;
        }
    }
    n
}

#[repr(C)]
#[derive(Default)]
pub struct Profile {
    id: Id,
    owner: Id,
    profile: usize,
    own: bool,
    linked: bool,
    joined: bool,
}

/// # Safety
/// Lend count exclusive records. The host interns profile names under
/// Swift string equality, with zero reserved for an absent name.
#[no_mangle]
pub unsafe extern "C" fn phantom_profile_owners(profiles: *mut Profile, count: usize) {
    let rows = unsafe { write(profiles, count) };
    let mut owners = HashMap::new();
    // An existing link takes priority even when its owner is no longer listed.
    for p in rows.iter().filter(|p| p.own && p.linked && p.profile != 0) {
        owners.entry(p.profile).or_insert(p.owner);
    }
    for row in rows {
        row.joined = false;
        if !row.own || row.linked || row.profile == 0 {
            continue;
        }
        let owner = *owners.entry(row.profile).or_insert(row.id);
        if owner != row.id {
            row.owner = owner;
            row.joined = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> Id {
        Id { bytes: [n; 16] }
    }

    #[test]
    fn canonical_names_round_trip_and_short_buffers_are_untouched() {
        let mut out = [0; 93];
        for (first, window, expected) in [
            (true, false, 12),
            (false, false, 49),
            (true, true, 56),
            (false, true, 93),
        ] {
            let space = if first { id(1) } else { id(202) };
            let n = unsafe {
                phantom_session_name(space, id(1), id(3), window, out.as_mut_ptr(), out.len())
            };
            assert_eq!(n, expected);
            let file = &out[..n];
            assert_eq!(candidate(file, 0, id(1), space), (!window).then_some(space));
            assert_eq!(
                candidate(file, 1, id(1), space),
                (!window && !first).then_some(space)
            );
            assert_eq!(
                candidate(file, 2, id(1), space),
                (window && !first).then_some(space)
            );
        }
        let before = out;
        assert_eq!(
            unsafe { phantom_session_name(id(2), id(1), id(3), true, out.as_mut_ptr(), 92) },
            0
        );
        assert_eq!(before, out);
    }

    #[test]
    fn only_complete_owned_rows_are_eligible_for_removal() {
        let target = "ABABABAB-ABAB-ABAB-ABAB-ABABABABABAB";
        for prefix in [
            "unknown",
            "other",
            "unreadable-123",
            "ABCDEFGH-1234-1234-1234-123456789ABC",
            "AAAAAAAA-AAAA-AAAA-AAAA-AAAAAAAAAAAA.unreadable-123",
            "",
        ] {
            let name = format!("session-window-{prefix}-{target}.json");
            assert!(candidate(name.as_bytes(), 2, id(1), id(171)).is_none());
        }
        let name = format!("session-window-{target}-{target}.json");
        assert!(candidate(name.as_bytes(), 2, id(1), id(172)).is_none());
        assert_eq!(candidate(name.as_bytes(), 2, id(1), id(171)), Some(id(171)));
    }

    #[test]
    fn invalid_name_offsets_fail_closed() {
        let mut rows = [File::default(); 2];
        let n = unsafe {
            phantom_session_files(
                b"session.json".as_ptr(),
                12,
                [12, 11].as_ptr(),
                2,
                0,
                id(1),
                id(2),
                rows.as_mut_ptr(),
            )
        };
        assert_eq!(n, 0);
    }

    #[test]
    fn damaged_rows_keep_first_valid_slot_and_exclude_pending_deletions() {
        let ids = [id(2), id(3), id(2), id(1), id(4)];
        let mut out = [0; 5];
        let n = unsafe {
            phantom_space_slots(
                ids.as_ptr(),
                ids.len(),
                [id(3), id(4)].as_ptr(),
                2,
                out.as_mut_ptr(),
            )
        };
        assert_eq!(out[..n], [0, 3]);
    }

    #[test]
    fn prior_link_wins_without_linking_shared_or_unnamed_profiles() {
        let mut rows = [1, 2, 3, 4, 5, 6].map(|n| Profile {
            id: id(n),
            profile: 1,
            own: true,
            ..Profile::default()
        });
        rows[1].own = false;
        rows[2].profile = 0;
        rows[3].linked = true;
        rows[3].owner = id(11);
        rows[4].profile = 2;
        rows[5].profile = 2;
        unsafe { phantom_profile_owners(rows.as_mut_ptr(), rows.len()) };
        assert_eq!(rows[0].owner, id(11));
        assert_eq!(rows[5].owner, id(5));
        assert_eq!(
            rows.map(|p| p.joined),
            [true, false, false, false, false, true]
        );
    }
}
