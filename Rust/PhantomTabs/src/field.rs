//! The command field. Swift supplies eligible tabs and Foundation-normalized
//! names. These indexes never hold a browser object, query or history entry.
use super::{read, search::score, write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{ptr, str};

pub(super) fn tokens(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|c| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
}

// The tab owns one record until its displayed name, page title, saved title
// or address changes. Keep word boundaries, even for a long terminal title.
pub struct PageName {
    pub(super) revision: u64,
    text: Vec<u8>,
    starts: Vec<usize>,
    pretty: String,
}

impl PageName {
    pub(super) fn new(text: &[u8], pretty: &str) -> Self {
        // Both a tab UUID and an allocation address can be reused while
        // the field stays open. Identify this immutable name record only.
        static NEXT: AtomicU64 = AtomicU64::new(1);
        // A query word contains only letters and numbers, so it can
        // never cross a delimiter. Only the start positions are needed.
        let starts = (0..text.len())
            .filter(|&i| {
                text[i].is_ascii_alphanumeric() && (i == 0 || !text[i - 1].is_ascii_alphanumeric())
            })
            .collect();
        Self {
            revision: NEXT.fetch_add(1, Ordering::Relaxed),
            text: text.to_vec(),
            starts,
            pretty: pretty.to_owned(),
        }
    }

    pub(super) fn named(&self, query: &[&[u8]]) -> bool {
        !query.is_empty()
            && query.iter().all(|q| {
                self.starts
                    .iter()
                    .any(|&start| self.text[start..].starts_with(q))
            })
    }

    pub(super) fn contains(&self, query: &str) -> bool {
        self.pretty.contains(query)
    }
}

/// # Safety
/// Both input slices must be readable for the call. Release the result once.
#[no_mangle]
pub unsafe extern "C" fn phantom_page_name(
    text: *const u8,
    n: usize,
    pretty: *const u8,
    m: usize,
) -> *mut PageName {
    let Ok(pretty) = str::from_utf8(read(pretty, m)) else {
        return ptr::null_mut();
    };
    Box::into_raw(Box::new(PageName::new(read(text, n), pretty)))
}

/// # Safety
/// Pass a live, exclusively owned page record, or null.
#[no_mangle]
pub unsafe extern "C" fn phantom_page_name_free(name: *mut PageName) {
    if !name.is_null() {
        drop(Box::from_raw(name));
    }
}

#[repr(C)]
pub struct OpenPage {
    pub(super) name: *const PageName,
    pub(super) touched: f64,
    pub(super) here: bool,
    pub(super) loose: bool,
}

#[repr(C)]
#[derive(Default)]
pub struct PageMatches {
    pub(super) count: usize,
    pub(super) named: bool,
}

#[derive(Default)]
struct Recent {
    slots: [usize; 3],
    len: usize,
}

impl Recent {
    fn insert(&mut self, rows: &[OpenPage], slot: usize) {
        let at = self.slots[..self.len]
            .iter()
            .position(|&old| rows[slot].touched > rows[old].touched)
            .unwrap_or(self.len);
        if at < self.slots.len() {
            self.len = self.slots.len().min(self.len + 1);
            self.slots[at..self.len].rotate_right(1);
            self.slots[at] = slot;
        }
    }
}

/// # Safety
/// Lend the row array and all referenced page records for this call. Output
/// must contain six distinct writable slots. Supply a lowercased ASCII query.
#[no_mangle]
pub unsafe extern "C" fn phantom_open_pages(
    rows: *const OpenPage,
    count: usize,
    query: *const u8,
    q: usize,
    out: *mut usize,
) -> PageMatches {
    let rows = read(rows, count);
    let Ok(query) = str::from_utf8(read(query, q)) else {
        return PageMatches::default();
    };
    if query.is_empty() {
        return PageMatches::default();
    }
    let words: Vec<_> = tokens(query.as_bytes()).collect();
    rank_pages(rows, write(out, 6), |_, page, loose| {
        let named = page.named(&words);
        (named || loose || page.contains(query), named)
    })
}

/// # Safety
/// All non-null name records must stay live for this ranking pass.
pub(super) unsafe fn rank_pages(
    rows: &[OpenPage],
    out: &mut [usize],
    mut classify: impl FnMut(usize, &PageName, bool) -> (bool, bool),
) -> PageMatches {
    let mut here = Recent::default();
    let mut elsewhere = Recent::default();
    let mut result = PageMatches::default();
    for (slot, row) in rows.iter().enumerate() {
        let Some(page) = row.name.as_ref() else {
            continue;
        };
        // Even a seventh match can suppress inline completion. URL path
        // substrings alone must never suppress it.
        let (matched, named) = classify(slot, page, row.loose);
        result.named |= named;
        if matched {
            let group = if row.here { &mut here } else { &mut elsewhere };
            group.insert(rows, slot);
        }
    }
    for group in [here, elsewhere] {
        out[result.count..result.count + group.len].copy_from_slice(&group.slots[..group.len]);
        result.count += group.len;
    }
    result
}

#[repr(C)]
pub struct CommandEnds {
    title: usize,
    words: usize,
    aliases: usize,
    layouts: usize,
    asks: usize,
}

fn names(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.split(|&b| b == 0).filter(|s| !s.is_empty())
}

impl CommandEnds {
    fn rank(&self, start: usize, bytes: &[u8], typed: &[u8], exact: &[u8]) -> Option<f64> {
        let title = bytes.get(start..self.title)?;
        let words = bytes.get(self.title..self.words)?;
        let aliases = bytes.get(self.words..self.aliases)?;
        let layouts = bytes.get(self.aliases..self.layouts)?;
        let asks = bytes.get(self.layouts..self.asks)?;
        if !exact.is_empty() && names(aliases).any(|name| name == exact) {
            return Some(4.0);
        }
        if typed.len() < 2 {
            return Some(0.0);
        }
        if names(layouts).any(|name| typed.len() >= 5.min(name.len()) && name.starts_with(typed))
            || (typed.contains(&b' ') && names(asks).any(|ask| ask.starts_with(typed)))
        {
            return Some(3.0);
        }
        Some(score(title, words, typed))
    }
}

/// # Safety
/// Lend a contiguous ASCII catalog, count field descriptors, the trimmed and
/// exact queries, and count separate output scores. Negative asks for Swift
/// matching when the corresponding entry has Unicode or invalid bounds.
#[no_mangle]
pub unsafe extern "C" fn phantom_commands(
    bytes: *const u8,
    n: usize,
    ends: *const CommandEnds,
    count: usize,
    typed: *const u8,
    t: usize,
    exact: *const u8,
    e: usize,
    out: *mut f64,
) {
    let bytes = read(bytes, n);
    let typed = read(typed, t);
    let exact = read(exact, e);
    let mut start = 0;
    for (row, result) in read(ends, count).iter().zip(write(out, count)) {
        *result = if start == row.asks {
            -1.0
        } else {
            row.rank(start, bytes, typed, exact).unwrap_or(-1.0)
        };
        start = row.asks;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_groups_match_a_stable_full_sort() {
        let loose = PageName::new(b"tasks", "host/issue");
        let named = PageName::new(b"issue tracker", "host/another");
        for n in 0..96 {
            let rows: Vec<_> = (0..n)
                .map(|i| OpenPage {
                    name: if i == 0 { &named } else { &loose },
                    here: i % 3 == 0,
                    touched: ((i * 41 + 3) % 13) as f64,
                    loose: false,
                })
                .collect();
            let mut slots: Vec<_> = (0..n).collect();
            slots.sort_by(|&a, &b| rows[b].touched.total_cmp(&rows[a].touched));
            let expected: Vec<_> = [true, false]
                .into_iter()
                .flat_map(|here| {
                    slots
                        .iter()
                        .copied()
                        .filter(move |i| (*i % 3 == 0) == here)
                        .take(3)
                })
                .collect();
            let mut out = [usize::MAX; 6];
            let hits = unsafe {
                phantom_open_pages(rows.as_ptr(), n, b"iss".as_ptr(), 3, out.as_mut_ptr())
            };
            assert_eq!(hits.named, n > 0);
            assert_eq!(&out[..hits.count], expected.as_slice());
            let hits = unsafe {
                phantom_open_pages(rows.as_ptr(), n, b"sue".as_ptr(), 3, out.as_mut_ptr())
            };
            assert!(!hits.named);
            assert!(!out[..hits.count].contains(&0));
        }
    }

    #[test]
    fn command_boundaries_and_exact_name_precedence() {
        let mut data = Vec::new();
        let mut add = |field: &[u8]| {
            data.extend_from_slice(field);
            data.len()
        };
        let row = CommandEnds {
            title: add(b"new private tab"),
            words: add(b"anonymous"),
            aliases: add(b"incognito\0private"),
            layouts: add(b"ny\0top bar"),
            asks: add(b"report bug\0send feedback"),
        };
        let rank = |q| row.rank(0, &data, q, q).unwrap();
        assert_eq!(rank(b"incognito"), 4.0);
        assert_eq!(rank(b"private"), 4.0);
        assert_eq!(rank(b"n"), 0.0);
        assert_eq!(rank(b"ny"), 3.0);
        assert_eq!(rank(b"top"), 0.0);
        assert_eq!(rank(b"top b"), 3.0);
        assert_eq!(rank(b"report b"), 3.0);
        assert_eq!(rank(b"report"), 0.0);
        assert_eq!(rank(b"tab pri"), 2.5);
        assert_eq!(rank(b"tab anon"), 1.0);
        assert!(row.rank(0, &data[..3], b"x", b"x").is_none());
    }
}
