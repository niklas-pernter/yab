//! Reuse only text classifications during an append-only field edit.
//! Eligibility, group and recency all belong to the current row snapshot.
use super::{
    field::{rank_pages, tokens, OpenPage, PageMatches},
    read, write,
};
use std::str;

#[derive(Clone, Copy, Default)]
struct Entry {
    revision: u64,
    matched: bool,
    named: bool,
    loose: bool,
}

#[derive(Default)]
pub struct Walk {
    entries: Vec<Entry>,
    length: usize,
    had_words: bool,
    #[cfg(test)]
    inspected: usize,
}

impl Walk {
    // The caller ends this walk when the bytes stop extending the
    // preceding query. Repeating it can still change which six tabs win.
    unsafe fn advance(&mut self, rows: &[OpenPage], query: &str, out: &mut [usize]) -> PageMatches {
        if query.is_empty() || !query.is_ascii() {
            self.entries.clear();
            return PageMatches::default();
        }
        let words: Vec<_> = tokens(query.as_bytes()).collect();
        self.entries.resize(rows.len(), Entry::default());
        let classify = |slot: usize, page: &super::field::PageName, loose: bool| {
            let old = self.entries[slot];
            let known = old.revision == page.revision && query.len() >= self.length;
            if known && query.len() == self.length && old.loose == loose {
                return (old.matched, old.named);
            }
            // Appending cannot rescue a failed URL substring. A failed
            // word prefix stays failed too, except when the old query
            // consisted entirely of punctuation and had no word yet.
            let check_name = !known || !self.had_words || old.named;
            let check_url = !known || old.matched;
            #[cfg(test)]
            if check_name || check_url {
                self.inspected += 1;
            }
            let named = check_name && page.named(&words);
            let matched = named || loose || (check_url && page.contains(query));
            self.entries[slot] = Entry {
                revision: page.revision,
                matched,
                named,
                loose,
            };
            (matched, named)
        };
        let result = unsafe { rank_pages(rows, out, classify) };
        self.length = query.len();
        self.had_words = !words.is_empty();
        result
    }
}

#[no_mangle]
pub extern "C" fn phantom_query_walk_new() -> *mut Walk {
    Box::into_raw(Box::new(Walk::default()))
}

/// # Safety
/// Release the edit exactly once after its last use.
#[no_mangle]
pub unsafe extern "C" fn phantom_query_walk_free(ptr: *mut Walk) {
    if !ptr.is_null() {
        drop(unsafe { Box::from_raw(ptr) });
    }
}

/// # Safety
/// Exclusively borrow an edit, readable rows and their live name records,
/// query bytes, and six separate writable output positions.
#[no_mangle]
pub unsafe extern "C" fn phantom_query_walk_match(
    ptr: *mut Walk,
    rows: *const OpenPage,
    count: usize,
    query: *const u8,
    length: usize,
    out: *mut usize,
) -> PageMatches {
    let Some(walk) = (unsafe { ptr.as_mut() }) else {
        return PageMatches::default();
    };
    let Ok(query) = str::from_utf8(unsafe { read(query, length) }) else {
        return PageMatches::default();
    };
    unsafe { walk.advance(read(rows, count), query, write(out, 6)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::field::{phantom_open_pages, PageName};

    fn row(name: &PageName, touched: f64, here: bool) -> OpenPage {
        OpenPage {
            name,
            touched,
            here,
            loose: false,
        }
    }

    fn compare(walk: &mut Walk, rows: &[OpenPage], query: &str) -> (Vec<usize>, bool) {
        let mut got = [usize::MAX; 6];
        let mut all = [usize::MAX; 6];
        let result = unsafe { walk.advance(rows, query, &mut got) };
        let expected = unsafe {
            phantom_open_pages(
                rows.as_ptr(),
                rows.len(),
                query.as_ptr(),
                query.len(),
                all.as_mut_ptr(),
            )
        };
        assert_eq!(result.count, expected.count);
        assert_eq!(result.named, expected.named);
        assert_eq!(got, all);
        (got[..result.count].to_vec(), result.named)
    }

    #[test]
    fn prefix_reuses_misses_but_keeps_url_only_hits_and_rechecks_names() {
        let title = PageName::new(b"session logs", "pages.test");
        let path = PageName::new(b"readme", "docs.test/session");
        let miss = PageName::new(b"nothing", "nomatch.test");
        let mut rows = [
            row(&title, 2., true),
            row(&path, 1., true),
            row(&miss, 3., true),
        ];
        let mut walk = Walk::default();
        assert_eq!(compare(&mut walk, &rows, "se"), (vec![0, 1], true));
        assert_eq!(walk.inspected, 3);
        assert_eq!(compare(&mut walk, &rows, "sess"), (vec![0, 1], true));
        assert_eq!(walk.inspected, 5);
        rows[0].here = false;
        assert_eq!(compare(&mut walk, &rows, "sess"), (vec![1, 0], true));
        assert_eq!(walk.inspected, 5);
        rows[2].name = &title;
        assert_eq!(compare(&mut walk, &rows, "sess"), (vec![2, 1, 0], true));
        assert_eq!(walk.inspected, 6);
        assert_eq!(compare(&mut walk, &rows, "session lo"), (vec![2, 0], true));
        assert_eq!(compare(&mut walk, &rows, "session lock"), (vec![], false));
    }

    #[test]
    fn punctuation_alone_does_not_prune_future_named_hits() {
        let title = PageName::new(b"project", "app.test");
        let mut walk = Walk::default();
        let rows = [row(&title, 1., true)];
        assert_eq!(compare(&mut walk, &rows, "/"), (vec![], false));
        assert_eq!(compare(&mut walk, &rows, "/pro"), (vec![0], true));
        assert_eq!(compare(&mut walk, &rows, "/proj..."), (vec![0], true));
    }

    #[test]
    fn only_recent_slots_return_but_hidden_match_still_counts() {
        let title = PageName::new(b"releases", "app.test");
        let path = PageName::new(b"other", "app.test/releases");
        let mut walk = Walk::default();
        let mut rows = (0..18)
            .map(|i| row(if i == 0 { &title } else { &path }, i as f64, i % 2 == 0))
            .collect::<Vec<_>>();
        assert_eq!(
            compare(&mut walk, &rows, "rel"),
            (vec![16, 14, 12, 17, 15, 13], true)
        );
        rows[2].touched = 90.;
        assert_eq!(
            compare(&mut walk, &rows, "rel"),
            (vec![2, 16, 14, 17, 15, 13], true)
        );
        rows.remove(0);
        assert!(!compare(&mut walk, &rows, "rele").1);
        rows.reverse();
        compare(&mut walk, &rows, "release");
        rows.truncate(2);
        compare(&mut walk, &rows, "releases");
    }

    #[test]
    fn replacement_with_the_same_slot_is_always_inspected() {
        let first = PageName::new(b"alpha", "example.test");
        let second = PageName::new(b"beta", "example.test");
        let mut walk = Walk::default();
        assert!(!compare(&mut walk, &[row(&first, 0., true)], "be").1);
        assert!(compare(&mut walk, &[row(&second, 0., true)], "bet").1);
        assert!(!compare(&mut walk, &[row(&first, 0., true)], "bet").1);
    }
}
