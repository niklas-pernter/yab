//! Bookmark matches for the command field. The bookmark revision owns the
//! index. Window-specific exclusions and overlap are scoped to one query.
use super::{field::tokens, read, write};
use std::{collections::BTreeMap, ops::Bound, ptr};

#[derive(Clone, Copy, Default)]
struct Block {
    hits: u64,
    next: u64,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum State {
    #[default]
    Unseen,
    Excluded,
    Shown,
}

#[repr(C)]
pub struct Overlap {
    key: usize,
    matched: bool,
}

pub struct SavedNames {
    words: BTreeMap<Vec<u8>, Vec<usize>>,
    keys: Vec<usize>,
    states: Vec<State>,
    blocks: Vec<Block>,
    touched: Vec<usize>,
}

impl SavedNames {
    fn build(bytes: &[u8], ends: &[usize], keys: &[usize]) -> Option<Self> {
        if ends.len() != keys.len() || keys.iter().any(|&key| key >= ends.len()) {
            return None;
        }
        let mut words = BTreeMap::<Vec<u8>, Vec<usize>>::new();
        let mut start = 0;
        for (slot, &end) in ends.iter().enumerate() {
            for word in tokens(bytes.get(start..end)?) {
                let hits = words.entry(word.to_vec()).or_default();
                if hits.last() != Some(&slot) {
                    hits.push(slot);
                }
            }
            start = end;
        }
        if start != bytes.len() {
            return None;
        }
        Some(Self {
            words,
            keys: keys.to_vec(),
            states: vec![State::Unseen; keys.len()],
            blocks: vec![Block::default(); keys.len().div_ceil(64)],
            touched: Vec::new(),
        })
    }

    // Only visit blocks reached by the first prefix. Repeated words and
    // overlapping prefixes set the same bit, once per matching bookmark.
    fn intersect(&mut self, query: &[u8]) {
        for (term, prefix) in tokens(query).enumerate() {
            let mut any = false;
            let bounds = (Bound::Included(prefix), Bound::Unbounded);
            for (word, slots) in self.words.range::<[u8], _>(bounds) {
                if !word.starts_with(prefix) {
                    break;
                }
                for &slot in slots {
                    let group = slot / 64;
                    let bit = 1_u64 << (slot % 64);
                    let block = &mut self.blocks[group];
                    if term == 0 {
                        if block.hits == 0 {
                            self.touched.push(group);
                        }
                        block.hits |= bit;
                        any = true;
                    } else if block.hits & bit != 0 {
                        block.next |= bit;
                        any = true;
                    }
                }
            }
            if term != 0 {
                for &group in &self.touched {
                    let block = &mut self.blocks[group];
                    block.hits = std::mem::take(&mut block.next);
                }
            }
            if !any {
                break;
            }
        }
    }

    fn find(
        &mut self,
        query: &[u8],
        excluded: &[usize],
        places: &mut [Overlap],
        out: &mut [usize],
    ) -> usize {
        if out.len() < self.keys.len() {
            return 0;
        }
        self.intersect(query);
        for &key in excluded {
            if let Some(state) = self.states.get_mut(key) {
                *state = State::Excluded;
            }
        }
        // Tree order wins, including when a later alias for a URL is the
        // only matching title. A rejected alias cannot hide a matching one.
        self.touched.sort_unstable();
        let mut used = 0;
        for group in self.touched.drain(..) {
            let mut bits = std::mem::take(&mut self.blocks[group].hits);
            while bits != 0 {
                let slot = group * 64 + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let state = &mut self.states[self.keys[slot]];
                if *state == State::Unseen {
                    *state = State::Shown;
                    out[used] = slot;
                    used += 1;
                }
            }
        }
        for place in places {
            place.matched = self.states.get(place.key) == Some(&State::Shown);
        }
        for &slot in &out[..used] {
            self.states[self.keys[slot]] = State::Unseen;
        }
        for &key in excluded {
            if let Some(state) = self.states.get_mut(key) {
                *state = State::Unseen;
            }
        }
        used
    }
}

/// # Safety
/// Supply readable bytes and count end offsets and Foundation equality
/// tokens. The index owns its data and must be released once.
#[no_mangle]
pub unsafe extern "C" fn phantom_saved_index(
    text: *const u8,
    n: usize,
    ends: *const usize,
    keys: *const usize,
    count: usize,
) -> *mut SavedNames {
    SavedNames::build(
        unsafe { read(text, n) },
        unsafe { read(ends, count) },
        unsafe { read(keys, count) },
    )
    .map_or(ptr::null_mut(), |index| Box::into_raw(Box::new(index)))
}

/// # Safety
/// Pass a live, exclusively owned index or null.
#[no_mangle]
pub unsafe extern "C" fn phantom_saved_names_free(index: *mut SavedNames) {
    if !index.is_null() {
        drop(unsafe { Box::from_raw(index) });
    }
}

/// # Safety
/// Exclusively borrow the index. Lend readable query bytes and exclusions,
/// distinct writable places, and one output slot per indexed page.
#[no_mangle]
pub unsafe extern "C" fn phantom_saved_batch(
    index: *mut SavedNames,
    query: *const u8,
    q: usize,
    excluded: *const usize,
    exclude_count: usize,
    places: *mut Overlap,
    place_count: usize,
    out: *mut usize,
    capacity: usize,
) -> usize {
    let Some(index) = (unsafe { index.as_mut() }) else {
        return 0;
    };
    index.find(
        unsafe { read(query, q) },
        unsafe { read(excluded, exclude_count) },
        unsafe { write(places, place_count) },
        unsafe { write(out, capacity) },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_postings_intersect_with_repeats_and_preserve_page_order() {
        let pages = [
            "new news now",
            "now.now",
            "new",
            "",
            "news new",
            "next new post",
            "99.net",
        ];
        let mut input = String::new();
        let ends: Vec<_> = pages
            .iter()
            .map(|p| {
                input.push_str(p);
                input.len()
            })
            .collect();
        let ids: Vec<usize> = (0..ends.len()).collect();
        let mut index = SavedNames::build(input.as_bytes(), &ends, &ids).unwrap();
        for q in [
            "n", "n n", "new.ne", "new.news", "9", "99-n", "net", "!!", "", "new pos", "z", "ew",
        ] {
            let query: Vec<_> = tokens(q.as_bytes()).collect();
            let expected: Vec<_> = (0..pages.len())
                .filter(|&i| {
                    !query.is_empty()
                        && query
                            .iter()
                            .all(|w| tokens(pages[i].as_bytes()).any(|t| t.starts_with(w)))
                })
                .collect();
            let mut out = vec![usize::MAX; pages.len()];
            let n = index.find(q.as_bytes(), &[], &mut [], &mut out);
            assert_eq!(&out[..n], expected.as_slice(), "{q}");
        }
        let mut out = [42; 2];
        let n = index.find(b"n", &[], &mut [], &mut out);
        assert_eq!(n, 0);
        assert_eq!(out, [42; 2]);
        assert!(SavedNames::build(b"ab", &[2, 1], &[0, 1]).is_none());
        assert!(SavedNames::build(b"ab", &[3], &[0]).is_none());
        assert!(SavedNames::build(b"ab", &[1], &[0]).is_none());
    }

    #[test]
    fn sparse_aliases_are_ordered_and_exclusions_are_per_window() {
        let mut data = String::new();
        let ends: Vec<_> = (0..4097)
            .map(|slot| {
                data.push_str(match slot {
                    0 => "zebra paint",
                    63 => "zebra pause",
                    64 => "zebra palm",
                    127 => "zebra paper",
                    4096 => "zebra panda",
                    _ => "other name",
                });
                data.len()
            })
            .collect();
        let mut keys: Vec<usize> = (0..ends.len()).collect();
        keys[64] = keys[0];
        keys[127] = keys[63];
        let mut index = SavedNames::build(data.as_bytes(), &ends, &keys).unwrap();
        let mut out = vec![usize::MAX; ends.len()];
        let mut places = [0, 63, 4096, usize::MAX].map(|key| Overlap {
            key,
            matched: false,
        });
        for (query, blocked, slots, overlaps) in [
            (
                "p z",
                &[0, 0][..],
                &[63, 4096][..],
                [false, true, true, false],
            ),
            ("p no", &[], &[], [false; 4]),
            ("p", &[], &[0, 63, 4096], [true, true, true, false]),
            ("pal", &[], &[64], [true, false, false, false]),
            ("pap", &[], &[127], [false, true, false, false]),
            ("", &[], &[], [false; 4]),
        ] {
            let count = index.find(query.as_bytes(), blocked, &mut places, &mut out);
            assert_eq!(&out[..count], slots, "{query}");
            assert_eq!(places.each_ref().map(|p| p.matched), overlaps, "{query}");
        }
        let n = index.find(b"o", &[], &mut [], &mut out);
        assert_eq!(n, ends.len() - 5);
        assert!(out[..n].windows(2).all(|s| s[0] < s[1]));
        assert_eq!(index.find(b"p", &[], &mut [], &mut out), 3);
        assert!(SavedNames::build(b"ab", &[2], &[]).is_none());
        assert!(SavedNames::build(b"ab", &[2], &[1]).is_none());
    }
}
