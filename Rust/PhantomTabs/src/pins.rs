//! Reconciliation of live shared pins. The host decides which stores and
//! tabs may participate. Identity and address matching never cross pools.
use super::{read, write, Pair};
use std::collections::{HashMap, HashSet};

type Id = [u8; 16];

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Pin {
    key: Id,
    start: usize,
    length: usize,
    has_address: bool,
    has_key: bool,
    asleep: bool,
    front: bool,
    dropped: bool,
    restore: bool,
    reuse: isize,
}

impl Pin {
    fn address<'a>(&self, bytes: &'a [u8]) -> Option<&'a [u8]> {
        self.has_address
            .then(|| bytes.get(self.start..self.start.checked_add(self.length)?))?
    }
}

// A counting pass avoids comparing or hashing either tab on every sort
// comparison. First occurrence wins. Unnamed items trail in input order.
fn ordered(tabs: &[Id], order: &[Id], out: &mut [usize]) {
    let mut places = HashMap::with_capacity(order.len());
    for (i, id) in order.iter().enumerate() {
        places.entry(*id).or_insert(i);
    }
    let mut starts = vec![0; order.len() + 1];
    for id in tabs {
        let slot = places.get(id).copied().unwrap_or(order.len());
        starts[slot] += 1;
    }
    let mut at = 0;
    for count in &mut starts {
        let n = *count;
        *count = at;
        at += n;
    }
    for (index, id) in tabs.iter().enumerate() {
        let slot = places.get(id).copied().unwrap_or(order.len());
        out[starts[slot]] = index;
        starts[slot] += 1;
    }
}

/// # Safety
/// Lend count tab IDs, norder saved IDs and count separate writable slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_pin_order(
    tabs: *const Id,
    count: usize,
    order: *const Id,
    norder: usize,
    out: *mut usize,
) {
    unsafe { ordered(read(tabs, count), read(order, norder), write(out, count)) }
}

fn claim(slots: Option<&mut Vec<usize>>, pool: &[Pin]) -> Option<usize> {
    let slots = slots?;
    while let Some(slot) = slots.pop() {
        if pool[slot].dropped {
            return Some(slot);
        }
    }
    None
}

fn matches(records: &mut [Pin], n: usize, bytes: &[u8], mode: u8, addresses: bool) -> bool {
    if n > records.len()
        || mode > 2
        || records
            .iter()
            .any(|r| r.has_address && r.address(bytes).is_none())
    {
        return false;
    }
    for r in records.iter_mut() {
        r.dropped = false;
        r.restore = false;
        r.reuse = -1;
    }
    if mode == 0 {
        // Calls and agents have no comparable address. Even multiple
        // copies of their page must stay alive.
        let mut seen = HashSet::with_capacity(records.len());
        for r in records {
            r.dropped = r
                .address(bytes)
                .is_some_and(|address| !seen.insert(address));
        }
        return true;
    }
    let (pool, incoming) = records.split_at_mut(n);
    if mode == 2 {
        // Follow only exact keys and consume the first copy once. A new
        // entry at an old URL is not entitled to take that local page.
        let mut by_id = HashMap::with_capacity(pool.len());
        for (i, r) in pool.iter_mut().enumerate().filter(|(_, p)| p.has_key) {
            if let std::collections::hash_map::Entry::Vacant(e) = by_id.entry(r.key) {
                e.insert(i);
                r.dropped = true;
            }
        }
        for r in incoming.iter_mut().filter(|p| p.has_key) {
            if let Some(slot) = by_id.remove(&r.key) {
                let p = &mut pool[slot];
                p.dropped = false;
                r.reuse = slot as isize;
                r.restore = addresses && p.asleep && !p.front;
            }
        }
    } else {
        // Turning sharing on consumes a local tab by key first, then by
        // address. The two indexes share the same claimed flag.
        let mut keys = HashMap::<Id, Vec<usize>>::new();
        let mut urls = HashMap::<&[u8], Vec<usize>>::new();
        for (i, p) in pool.iter_mut().enumerate().rev() {
            if p.has_key {
                keys.entry(p.key).or_default().push(i);
            }
            if let Some(url) = p.address(bytes) {
                urls.entry(url).or_default().push(i);
            }
            p.dropped = true;
        }
        for r in incoming {
            let key = if r.has_key {
                keys.get_mut(&r.key)
            } else {
                None
            };
            if let Some(i) =
                claim(key, pool).or_else(|| claim(urls.get_mut(r.address(bytes)?), pool))
            {
                pool[i].dropped = false;
                r.reuse = i as isize;
            }
        }
    }
    true
}

/// # Safety
/// Lend count mutable records and a disjoint readable buffer of bytes.
#[no_mangle]
pub unsafe extern "C" fn phantom_pin_match(
    records: *mut Pin,
    count: usize,
    pool: usize,
    data: *const u8,
    bytes: usize,
    mode: u8,
    addresses: bool,
) -> bool {
    unsafe {
        matches(
            write(records, count),
            pool,
            read(data, bytes),
            mode,
            addresses,
        )
    }
}

fn pairs(ids: &[Id], pairs: &[Pair], local: usize, mode: u8, keep: &mut [bool]) {
    let members: HashSet<_> = ids.iter().copied().collect();
    let mut taken = HashSet::new();
    let together = |p: &Pair| members.contains(&p.first) && members.contains(&p.second);
    for (i, p) in pairs.iter().enumerate() {
        if (mode == 0 && i < local) || (mode == 1 && i >= local) {
            taken.extend([p.first, p.second]);
        }
    }
    for (i, p) in pairs.iter().enumerate() {
        let free = !taken.contains(&p.first) && !taken.contains(&p.second);
        keep[i] = match mode {
            // A space's splits take precedence over shared pairs on entry.
            0 => i < local || (together(p) && free),
            // Cross-window edits replace shared pairs, including a separation.
            1 => i >= local || (!together(p) && free),
            // Park the pair if either page stays outside the visible row.
            2 => together(p),
            _ => false,
        };
    }
}

/// # Safety
/// Lend count IDs, npairs splits and npairs independent writable flags.
#[no_mangle]
pub unsafe extern "C" fn phantom_pin_pairs(
    ids: *const Id,
    count: usize,
    links: *const Pair,
    npairs: usize,
    local: usize,
    mode: u8,
    keep: *mut bool,
) {
    unsafe {
        pairs(
            read(ids, count),
            read(links, npairs),
            local,
            mode,
            write(keep, npairs),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn local(key: u8, address: usize) -> Pin {
        Pin {
            key: [key; 16],
            start: address,
            length: 1,
            has_key: true,
            has_address: true,
            asleep: true,
            ..Pin::default()
        }
    }

    #[test]
    fn restored_order_keeps_unnamed_and_repeated_items_stable() {
        let ids = [3, 2, 3, 1, 4, 2].map(|n| [n; 16]);
        let mut out = [0; 6];
        ordered(&ids, &[[2; 16], [1; 16], [2; 16]], &mut out);
        assert_eq!(out, [1, 5, 3, 0, 2, 4]);
    }

    #[test]
    fn missing_addresses_do_not_collide_and_invalid_ranges_reject_the_batch() {
        let mut row = [
            local(1, 0),
            Pin::default(),
            local(2, 0),
            Pin::default(),
            local(3, 1),
        ];
        assert!(matches(&mut row, 5, b"ab", 0, false));
        assert_eq!(row.map(|r| r.dropped), [false, false, true, false, false]);
        row[1] = local(4, usize::MAX);
        assert!(!matches(&mut row, 5, b"ab", 0, false));
    }

    #[test]
    fn share_consumes_a_key_before_an_address_and_never_reuses_a_page_twice() {
        let mut row = [
            local(1, 0),
            local(2, 0),
            local(3, 1),
            local(2, 1),
            local(9, 0),
            local(1, 0),
        ];
        assert!(matches(&mut row, 3, b"ab", 1, false));
        assert_eq!(row[3].reuse, 1);
        assert_eq!(row[4].reuse, 0);
        assert_eq!(row[5].reuse, -1);
        assert!(row[2].dropped);
    }

    #[test]
    fn following_uses_only_the_first_key_and_never_navigates_the_front_tab() {
        let mut row = [
            local(1, 0),
            local(2, 0),
            local(3, 1),
            local(3, 1),
            local(2, 1),
            local(1, 0),
            local(2, 0),
        ];
        row[0].front = true;
        assert!(matches(&mut row, 4, b"ab", 2, true));
        assert_eq!(row[4].reuse, 1);
        assert!(row[4].restore);
        assert_eq!(row[5].reuse, 0);
        assert!(!row[5].restore);
        assert_eq!(row[6].reuse, -1);
        assert!(row[2].dropped && !row[3].dropped);
    }

    #[test]
    fn partition_and_replacement_respect_unrelated_pairs() {
        let split = |(a, b)| Pair {
            first: [a; 16],
            second: [b; 16],
        };
        let row = [(0, 1), (2, 3), (4, 5), (6, 7), (1, 3), (8, 9)].map(split);
        let ids = [0, 1, 3, 6, 7, 8].map(|n| [n; 16]);
        let mut keep = [false; 6];
        pairs(&ids, &row, 4, 0, &mut keep);
        assert_eq!(keep, [true, true, true, true, false, false]);
        pairs(&ids, &row, 4, 1, &mut keep);
        assert_eq!(keep, [false, false, true, false, true, true]);
        pairs(&ids, &row, 4, 2, &mut keep);
        assert_eq!(keep, [true, false, false, true, true, false]);
    }
}
