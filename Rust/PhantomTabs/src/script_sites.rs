//! Precompile the broad host scopes used when a WebKit tab is armed.
//! Never evaluate script code or decide a profile grant here. The runtime
//! still checks the complete URL against its exact include/exclude rules.

use crate::read;
use std::collections::HashMap;

#[repr(C)]
pub struct Scope {
    slot: usize,
    end: usize,
    kind: u8, // 0 everywhere, 1 domain, 2 written wildcard
}

#[repr(C)]
pub struct Hits {
    slots: *const usize,
    count: usize,
    supported: bool,
}

#[derive(Default)]
pub struct Index {
    global: Vec<usize>,
    domains: HashMap<String, Vec<usize>>,
    stems: HashMap<String, Vec<usize>>,
    hits: Vec<usize>,
}

impl Index {
    fn build(bytes: &[u8], scopes: &[Scope], records: usize) -> Option<Self> {
        if !bytes.is_ascii() {
            return None;
        }
        let mut start = 0;
        let mut index = Self::default();
        for scope in scopes {
            if scope.slot >= records {
                return None;
            }
            let text = std::str::from_utf8(bytes.get(start..scope.end)?).ok()?;
            match scope.kind {
                0 if text.is_empty() => index.global.push(scope.slot),
                1 => index
                    .domains
                    .entry(text.to_owned())
                    .or_default()
                    .push(scope.slot),
                2 => {
                    // Match Userscript.mayRun's deliberately broad prefilter.
                    let stem = text
                        .split('*')
                        .find(|part| !part.is_empty())
                        .unwrap_or(text)
                        .replace(".tld", "");
                    if stem.is_empty() {
                        return None;
                    }
                    index.stems.entry(stem).or_default().push(scope.slot);
                }
                _ => return None,
            }
            start = scope.end;
        }
        (start == bytes.len()).then_some(index)
    }

    fn lookup(&mut self, host: Option<&str>) -> Option<&[usize]> {
        self.hits.clear();
        self.hits.extend_from_slice(&self.global);
        if let Some(host) = host {
            // Swift handles Unicode normalization and grapheme boundaries.
            if !host.is_ascii() {
                return None;
            }
            // A host and each of its parent domains. Stripping "www." is
            // covered by the first label boundary. Never match a partial label.
            let mut suffix = host;
            loop {
                if let Some(slots) = self.domains.get(suffix) {
                    self.hits.extend_from_slice(slots);
                }
                let Some((_, rest)) = suffix.split_once('.') else {
                    break;
                };
                suffix = rest;
            }
            for (stem, slots) in &self.stems {
                if host.contains(stem.as_str()) {
                    self.hits.extend_from_slice(slots);
                }
            }
        }
        self.hits.sort_unstable();
        self.hits.dedup();
        Some(&self.hits)
    }
}

/// # Safety
/// Both buffers must be readable for the given lengths during the call.
#[no_mangle]
pub unsafe extern "C" fn phantom_script_sites_new(
    bytes: *const u8,
    length: usize,
    scopes: *const Scope,
    count: usize,
    records: usize,
) -> *mut Index {
    unsafe { Index::build(read(bytes, length), read(scopes, count), records) }
        .map_or(std::ptr::null_mut(), |index| Box::into_raw(Box::new(index)))
}

/// # Safety
/// Release a live index once with no outstanding readers, or pass null.
#[no_mangle]
pub unsafe extern "C" fn phantom_script_sites_free(index: *mut Index) {
    if !index.is_null() {
        drop(unsafe { Box::from_raw(index) });
    }
}

/// # Safety
/// The index must be exclusively borrowed, and the host readable for length
/// bytes. The returned slots expire on the next lookup or destruction.
#[no_mangle]
pub unsafe extern "C" fn phantom_script_sites_lookup(
    index: *mut Index,
    host: *const u8,
    length: usize,
    present: bool,
) -> Hits {
    let unsupported = Hits {
        slots: std::ptr::null(),
        count: 0,
        supported: false,
    };
    let Some(index) = (unsafe { index.as_mut() }) else {
        return unsupported;
    };
    let Ok(text) = std::str::from_utf8(unsafe { read(host, length) }) else {
        return unsupported;
    };
    let Some(slots) = index.lookup(present.then_some(text)) else {
        return unsupported;
    };
    Hits {
        slots: slots.as_ptr(),
        count: slots.len(),
        supported: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_install_order_without_duplicate_matches() {
        let rules = [
            (0, 1, "example.org"),
            (1, 2, "news.*"),
            (2, 0, ""),
            (3, 1, "news.example.org"),
            (3, 2, "example.tld"),
        ];
        let mut bytes = vec![];
        let scopes: Vec<_> = rules
            .into_iter()
            .map(|(slot, kind, value)| {
                bytes.extend_from_slice(value.as_bytes());
                Scope {
                    slot,
                    kind,
                    end: bytes.len(),
                }
            })
            .collect();
        let mut index = Index::build(&bytes, &scopes, 4).unwrap();
        assert_eq!(
            index.lookup(Some("www.news.example.org")).unwrap(),
            &[0, 1, 2, 3]
        );
        assert_eq!(index.lookup(Some("example.org")).unwrap(), &[0, 2, 3]);
        assert_eq!(index.lookup(Some("notexample.org")).unwrap(), &[2, 3]);
        assert_eq!(index.lookup(Some("news.co.uk")).unwrap(), &[1, 2]);
        assert_eq!(index.lookup(None).unwrap(), &[2]);
        assert!(index.lookup(Some("bücher.org")).is_none());
        assert_eq!(index.lookup(Some("other.site")).unwrap(), &[2]);
    }

    #[test]
    fn rejects_partial_or_unknown_scope_tables() {
        let make = |slot, end, kind| Index::build(b"x", &[Scope { slot, end, kind }], 1);
        assert!(make(1, 1, 1).is_none());
        assert!(make(0, 1, 3).is_none());
        assert!(make(0, 2, 1).is_none());
        assert!(make(0, 0, 1).is_none());
        assert!(make(0, 1, 0).is_none());
        assert!(make(0, 1, 1).is_some());
    }
}
