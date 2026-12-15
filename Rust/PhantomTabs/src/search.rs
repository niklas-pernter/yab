//! Matching on Swift-normalized ASCII. The caller keeps Unicode grapheme
//! boundary and normalization behavior with String for all other text.
use super::{read, write};

fn word(text: &[u8], token: &[u8]) -> bool {
    text.split(|b| !b.is_ascii_alphanumeric())
        .any(|w| w.starts_with(token))
}

pub(super) fn score(title: &[u8], keywords: &[u8], query: &[u8]) -> f64 {
    if title.starts_with(query) {
        return 3.0;
    }
    let mut value = 2.5;
    for token in query
        .split(|&b| matches!(b, 9..=13 | 32))
        .filter(|v| !v.is_empty())
    {
        if !word(title, token) {
            if !word(keywords, token) {
                return 0.0;
            }
            value = 1.0;
        }
    }
    value
}

/// # Safety
/// Lend three immutable byte arrays of the indicated lengths for this call.
#[no_mangle]
pub unsafe extern "C" fn phantom_word_score(
    title: *const u8,
    n: usize,
    words: *const u8,
    m: usize,
    query: *const u8,
    q: usize,
) -> f64 {
    score(read(title, n), read(words, m), read(query, q))
}

fn matches(text: &[u8], words: &[&[u8]]) -> bool {
    words
        .iter()
        .all(|w| text.windows(w.len()).any(|at| at == *w))
}

/// # Safety
/// Lend text and query bytes, count exclusive end offsets and a distinct
/// writable array of count slots. Returns only matching positions.
#[no_mangle]
pub unsafe extern "C" fn phantom_bookmarks(
    text: *const u8,
    n: usize,
    ends: *const usize,
    count: usize,
    query: *const u8,
    q: usize,
    out: *mut usize,
) -> usize {
    let text = read(text, n);
    let words: Vec<_> = read(query, q)
        .split(|&b| b == b' ')
        .filter(|w| !w.is_empty())
        .collect();
    let out = write(out, count);
    let mut start = 0;
    let mut used = 0;
    for (slot, &end) in read(ends, count).iter().enumerate() {
        let Some(row) = text.get(start..end) else {
            return 0;
        };
        if matches(row, &words) {
            out[used] = slot;
            used += 1;
        }
        start = end;
    }
    used
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rank_and_boundaries() {
        let rank = |q: &[u8]| score(b"open private tab", b"incognito new", q);
        assert_eq!(rank(b"open pr"), 3.0);
        assert_eq!(rank(b"tab\tpri"), 2.5);
        assert_eq!(rank(b"new pri"), 1.0);
        assert_eq!(rank(b"riv"), 0.0);
        assert!(matches(b"site example.net", &[b"ite", b"ample"]));
        assert!(!matches(b"site example.net", &[b"ite", b"foo"]));
    }
}
