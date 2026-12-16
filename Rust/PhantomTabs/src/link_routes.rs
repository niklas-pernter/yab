//! The host supplies parsed, case-folded components. Compile the user's
//! routing rules once, without keeping any address that was looked up.
use super::{read, write};
use std::{cmp::Reverse, collections::HashMap, ptr};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Rule {
    host: usize,
    end: usize,
    order: isize,
    pattern: bool,
}

// Character comparisons for non-ASCII text and CRLF belong to Swift.
fn supported(text: &[u8]) -> bool {
    text.is_ascii() && !text.contains(&b'\r') && !text.contains(&b'\n')
}

// Between stars, each literal is found once from left to right. The
// precomputed failure links avoid rescanning long paths and queries.
struct Literal {
    text: Vec<u8>,
    failure: Vec<usize>,
}

impl Literal {
    fn new(text: &[u8]) -> Self {
        let mut failure = vec![0; text.len()];
        let mut n = 0;
        for i in 1..text.len() {
            while n > 0 && text[n] != text[i] {
                n = failure[n - 1];
            }
            if text[n] == text[i] {
                n += 1;
            }
            failure[i] = n;
        }
        Self {
            text: text.to_vec(),
            failure,
        }
    }

    fn after<'a>(&self, text: &'a [u8]) -> Option<&'a [u8]> {
        let mut n = 0;
        for (i, &byte) in text.iter().enumerate() {
            while n > 0 && self.text[n] != byte {
                n = self.failure[n - 1];
            }
            if self.text[n] == byte {
                n += 1;
            }
            if n == self.text.len() {
                return Some(&text[i + 1..]);
            }
        }
        None
    }
}

struct Glob {
    prefix: Vec<u8>,
    middle: Vec<Literal>,
    suffix: Vec<u8>,
}

impl Glob {
    fn new(pattern: &[u8]) -> Option<Self> {
        let mut parts = pattern.split(|&b| b == b'*');
        let prefix = parts.next()?.to_vec();
        let suffix = parts.next_back()?.to_vec();
        let middle = parts
            .filter(|part| !part.is_empty())
            .map(Literal::new)
            .collect();
        Some(Self {
            prefix,
            middle,
            suffix,
        })
    }

    fn matches(&self, text: &[u8]) -> bool {
        let Some(mut rest) = text
            .strip_prefix(self.prefix.as_slice())
            .and_then(|rest| rest.strip_suffix(self.suffix.as_slice()))
        else {
            return false;
        };
        for item in &self.middle {
            let Some(tail) = item.after(rest) else {
                return false;
            };
            rest = tail;
        }
        true
    }
}

struct Site {
    slot: usize,
    path: Vec<u8>,
}

impl Site {
    fn covers(&self, path: &[u8]) -> bool {
        self.path.is_empty()
            || path
                .strip_prefix(self.path.as_slice())
                .is_some_and(|rest| rest.is_empty() || rest[0] == b'/')
    }
}

#[derive(Default)]
pub struct Index {
    count: usize,
    longest: usize,
    hosts: HashMap<Vec<u8>, Vec<Site>>,
    patterns: Vec<(usize, Glob)>,
}

impl Index {
    fn compile(bytes: &[u8], rules: &[Rule], manual: bool, order: &mut [usize]) -> Option<Self> {
        if !supported(bytes) || rules.len() != order.len() {
            return None;
        }
        let mut start = 0;
        let mut rows = Vec::with_capacity(rules.len());
        for (slot, rule) in rules.iter().enumerate() {
            let host = bytes.get(start..rule.host)?;
            let path = bytes.get(rule.host..rule.end)?;
            let priority = if rule.pattern {
                if !host.is_empty() {
                    return None;
                }
                (true, path.iter().filter(|&&b| b != b'*').count(), 0)
            } else {
                (false, path.len(), host.len())
            };
            rows.push((slot, host, path, priority, rule.order));
            start = rule.end;
        }
        if start != bytes.len() {
            return None;
        }
        if !manual {
            rows.sort_unstable_by_key(|&(slot, _, _, priority, tie)| {
                (Reverse(priority), tie, slot)
            });
        }
        let mut index = Self {
            count: rows.len(),
            ..Self::default()
        };
        for (slot, (source, host, path, priority, _)) in rows.into_iter().enumerate() {
            order[slot] = source;
            if priority.0 {
                index.patterns.push((slot, Glob::new(path)?));
            } else {
                index.longest = index.longest.max(host.len());
                index.hosts.entry(host.to_vec()).or_default().push(Site {
                    slot,
                    path: path.to_vec(),
                });
            }
        }
        Some(index)
    }

    fn site(&self, mut host: &[u8], path: &[u8]) -> usize {
        let mut best = self.count;
        if self.hosts.is_empty() {
            return best;
        }
        loop {
            if host.len() <= self.longest {
                if let Some(sites) = self.hosts.get(host) {
                    for site in sites {
                        if site.slot >= best {
                            break;
                        }
                        if site.covers(path) {
                            best = site.slot;
                            break;
                        }
                    }
                }
            }
            if best == 0 {
                break;
            }
            // A parent host is eligible only across a complete label.
            let Some(dot) = host.iter().position(|&b| b == b'.') else {
                break;
            };
            host = &host[dot + 1..];
        }
        best
    }

    fn best(&self, host: &[u8], path: &[u8], pattern_host: &[u8], query: &[u8]) -> usize {
        if !supported(host) || !supported(path) {
            return usize::MAX;
        }
        let mut best = self.site(host, path);
        if self.patterns.first().is_none_or(|p| p.0 >= best) {
            return best;
        }
        if !supported(pattern_host) || !supported(query) {
            return usize::MAX;
        }
        let root = path.is_empty() || path == b"/";
        let mut address = Vec::with_capacity(pattern_host.len() + path.len() + query.len() + 1);
        address.extend_from_slice(pattern_host);
        if !root {
            address.extend_from_slice(path);
        }
        address.extend_from_slice(query);
        // Also try the optional slash at the site root. An earlier rule
        // matching only the second spelling must beat one matching the first.
        for slash in [false, true] {
            if slash {
                if !root || best == 0 {
                    break;
                }
                address.insert(pattern_host.len(), b'/');
            }
            for (slot, pattern) in &self.patterns {
                if *slot >= best {
                    break;
                }
                if pattern.matches(&address) {
                    best = *slot;
                    break;
                }
            }
        }
        best
    }
}

/// # Safety
/// Lend readable bytes and count rules, plus count initialized positions
/// in a separate writable buffer. Release a returned index exactly once.
#[no_mangle]
pub unsafe extern "C" fn phantom_link_routes_new(
    bytes: *const u8,
    length: usize,
    rules: *const Rule,
    count: usize,
    manual: bool,
    order: *mut usize,
) -> *mut Index {
    unsafe {
        Index::compile(
            read(bytes, length),
            read(rules, count),
            manual,
            write(order, count),
        )
    }
    .map_or(ptr::null_mut(), |index| Box::into_raw(Box::new(index)))
}

/// # Safety
/// Release once, after the last lookup.
#[no_mangle]
pub unsafe extern "C" fn phantom_link_routes_free(index: *mut Index) {
    if !index.is_null() {
        drop(unsafe { Box::from_raw(index) });
    }
}

/// # Safety
/// Borrow a live immutable index and four readable component buffers.
#[no_mangle]
pub unsafe extern "C" fn phantom_link_routes_best(
    index: *const Index,
    host: *const u8,
    host_len: usize,
    path: *const u8,
    path_len: usize,
    pattern_host: *const u8,
    pattern_len: usize,
    query: *const u8,
    query_len: usize,
) -> usize {
    let Some(index) = (unsafe { index.as_ref() }) else {
        return usize::MAX;
    };
    unsafe {
        index.best(
            read(host, host_len),
            read(path, path_len),
            read(pattern_host, pattern_len),
            read(query, query_len),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(list: &[(&str, &str, isize)], manual: bool) -> (Index, Vec<usize>) {
        let mut order = vec![0; list.len()];
        let mut bytes = Vec::new();
        let mut rules = Vec::new();
        for &(host, path, tie) in list {
            bytes.extend_from_slice(host.as_bytes());
            let split = bytes.len();
            bytes.extend_from_slice(path.as_bytes());
            rules.push(Rule {
                host: split,
                end: bytes.len(),
                order: tie,
                pattern: host.is_empty(),
            });
        }
        let index = Index::compile(&bytes, &rules, manual, &mut order).unwrap();
        (index, order)
    }

    #[test]
    fn specificity_and_manual_order_agree_with_display_slots() {
        let rules = [
            ("site.test", "", 0),
            ("dev.site.test", "/org", 10),
            ("site.test", "/org", 2),
            ("", "*dev*", 7),
            ("", "*org*", 3),
            ("site.test", "/org/repo", 8),
        ];
        let (index, order) = compile(&rules, false);
        assert_eq!(order, [4, 3, 5, 1, 2, 0]);
        assert_eq!(
            index.best(b"dev.site.test", b"/org/repo", b"dev.site.test", b""),
            0
        );
        let (index, order) = compile(&rules, true);
        assert_eq!(order, [0, 1, 2, 3, 4, 5]);
        assert_eq!(
            index.best(b"dev.site.test", b"/org/repo", b"dev.site.test", b""),
            0
        );
    }

    #[test]
    fn only_match_complete_host_and_path_boundaries() {
        let (index, _) = compile(
            &[("site.test", "/acme", 0), ("tools.site.test", "", 0)],
            true,
        );
        assert_eq!(index.site(b"tools.site.test", b"/acme/jobs"), 0);
        assert_eq!(index.site(b"tools.site.test", b"/acme"), 0);
        assert_eq!(index.site(b"tools.site.test", b"/acme2"), 1);
        assert_eq!(index.site(b"notsite.test", b"/acme"), 2);
        assert_eq!(index.site(b"site.test", b"/acme2"), 2);
    }

    #[test]
    fn optional_slash_matches_in_priority_order() {
        let (index, _) = compile(
            &[("", "*.site.test/?q=build", 0), ("", "*.site.test?q=*", 0)],
            true,
        );
        for path in [b"".as_slice(), b"/".as_slice()] {
            assert_eq!(
                index.best(b"dev.site.test", path, b"dev.site.test", b"?q=build"),
                0
            );
            assert_eq!(
                index.best(b"dev.site.test", path, b"dev.site.test", b"?q=else"),
                1
            );
        }
    }

    #[test]
    fn wildcard_literals_are_anchored_non_overlapping_and_case_preserving() {
        let glob = Glob::new(b"ab**ab*?q=[x]+*end").unwrap();
        assert!(glob.matches(b"abab?q=[x]+end"));
        assert!(!glob.matches(b"ab?q=[x]+end"));
        assert!(!glob.matches(b"abab?q=xend"));
        assert!(!glob.matches(b"abab?q=[x]+END"));
        assert!(!Glob::new(b"aa*aa").unwrap().matches(b"aaa"));
        assert!(Glob::new(b"*aaaab*").unwrap().matches(b"aaaaaabbbb"));
    }

    #[test]
    fn unicode_and_bad_ranges_request_swift_matching() {
        let (index, _) = compile(&[("site.test", "/news", 0)], true);
        assert_eq!(
            index.best(b"site.test", "/café".as_bytes(), b"", b""),
            usize::MAX
        );
        let bad = Rule {
            host: 2,
            end: 1,
            order: 0,
            pattern: false,
        };
        assert!(Index::compile(b"xx", &[bad], false, &mut [0]).is_none());
        assert!(
            Index::compile("ß".as_bytes(), &[Rule { end: 2, ..bad }], false, &mut [0]).is_none()
        );
    }
}
