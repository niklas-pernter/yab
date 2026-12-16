//! Dynamic command destinations. A title and its aliases are separate
//! exact names, but a single combined title for word-prefix scoring.
//! No destinations or queries survive the synchronous call.
use super::{read, search::score, write};
use std::str;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Name {
    end: usize,
    last: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Hit {
    slot: usize,
    score: f64,
}

fn whitespace(c: char) -> bool {
    matches!(c, '\t'..='\r' | ' ')
}

// Mirror Command.normalizedName for ASCII labels and the ellipses Yab
// appends to actions. Preserve inner punctuation and collapse whitespace
// only for exact matches, never for partial title or word matches.
fn exact_name(name: &[u8], exact: &[u8]) -> Option<bool> {
    let name = str::from_utf8(name).ok()?;
    if !name.is_ascii() && !name.chars().all(|c| c.is_ascii() || c == '…') {
        return None;
    }
    let trimmed = name.trim_matches(whitespace).trim_matches(['.', '…']);
    if trimmed.as_bytes() == exact {
        return Some(true);
    }
    let words = trimmed
        .split(whitespace)
        .filter(|word| !word.is_empty())
        .map(str::as_bytes);
    Some(words.eq(exact.split(|&b| b == b' ').filter(|word| !word.is_empty())))
}

fn matches(
    bytes: &mut [u8],
    names: &[Name],
    typed: &[u8],
    exact: &[u8],
    hits: &mut [Hit],
) -> Option<usize> {
    if !typed.is_ascii() || !exact.is_ascii() {
        return None;
    }
    bytes.make_ascii_lowercase();
    let mut start = 0;
    let mut title = 0;
    let mut slot = 0;
    let mut used = 0;
    let mut native = false;
    let mut named = false;
    for name in names {
        let text = bytes.get(start..name.end)?;
        if bytes.get(name.end) != Some(&b' ') {
            return None;
        }
        start = name.end + 1;
        if !native {
            if let Some(exact) = exact_name(text, exact) {
                named |= exact;
            } else {
                native = true;
            }
        }
        if !name.last {
            continue;
        }
        let rank = if native {
            -1.0
        } else if named {
            4.0
        } else if typed.is_empty() {
            0.0
        } else {
            score(bytes.get(title..name.end)?, b"", typed)
        };
        if rank != 0.0 {
            *hits.get_mut(used)? = Hit { slot, score: rank };
            used += 1;
        }
        title = start;
        slot += 1;
        named = false;
        native = false;
    }
    (start == bytes.len() && title == start && slot == hits.len()).then_some(used)
}

/// # Safety
/// Lend initialized disjoint arrays for the indicated counts. The byte
/// buffer and output are exclusive. Supply an empty typed slice when the
/// partial query is shorter than two Swift characters.
#[no_mangle]
pub unsafe extern "C" fn phantom_target_search(
    bytes: *mut u8,
    length: usize,
    names: *const Name,
    count: usize,
    typed: *const u8,
    typed_len: usize,
    exact: *const u8,
    exact_len: usize,
    hits: *mut Hit,
    targets: usize,
) -> usize {
    unsafe {
        matches(
            write(bytes, length),
            read(names, count),
            read(typed, typed_len),
            read(exact, exact_len),
            write(hits, targets),
        )
    }
    .unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(targets: &[&[&str]], typed: &[u8], exact: &[u8]) -> Vec<Hit> {
        let mut bytes = Vec::new();
        let mut names = Vec::new();
        for target in targets {
            for (index, name) in target.iter().enumerate() {
                bytes.extend_from_slice(name.as_bytes());
                names.push(Name {
                    end: bytes.len(),
                    last: index + 1 == target.len(),
                });
                bytes.push(b' ');
            }
        }
        let mut hits = vec![Hit::default(); targets.len()];
        let count = matches(&mut bytes, &names, typed, exact, &mut hits).unwrap();
        hits.truncate(count);
        hits
    }

    #[test]
    fn exact_title_and_alias_do_not_change_catalog_order() {
        let targets: &[&[&str]] = &[
            &["Move To Build Tools"],
            &["Unrelated"],
            &["Move Tabs to Folder Build", "Move   to\tBuild..."],
            &["Move to Build…"],
            &["Build Tools", "Move to Tools"],
        ];
        assert_eq!(
            search(targets, b"move to build", b"move to build"),
            vec![
                Hit { slot: 0, score: 3. },
                Hit { slot: 2, score: 4. },
                Hit { slot: 3, score: 4. },
                Hit {
                    slot: 4,
                    score: 2.5
                },
            ]
        );
    }

    #[test]
    fn aliases_are_separate_for_exact_matching_and_joined_for_word_prefixes() {
        let targets: &[&[&str]] = &[&["Build", "Tools", "X"], &["Explore"]];
        assert_eq!(
            search(targets, b"build tools", b"build tools"),
            vec![Hit { slot: 0, score: 3. }]
        );
        assert_eq!(
            search(targets, b"too bu", b"too bu"),
            vec![Hit {
                slot: 0,
                score: 2.5
            }]
        );
        assert_eq!(search(targets, b"", b"x"), vec![Hit { slot: 0, score: 4. }]);
        assert!(search(targets, b"", b"b").is_empty());
        assert!(search(targets, b"ool", b"ool").is_empty());
    }

    #[test]
    fn embedded_nul_is_not_an_alias_or_target_boundary() {
        let targets: &[&[&str]] = &[&["Move to Build\0Tools"], &["Move to Build"]];
        assert_eq!(
            search(targets, b"tools", b"tools"),
            vec![Hit {
                slot: 0,
                score: 2.5
            }]
        );
    }

    #[test]
    fn mixed_names_defer_only_their_own_destination() {
        let targets: &[&[&str]] = &[
            &["Open Git"],
            &["Open Zürich", "Open Git"],
            &["Open GitHub"],
        ];
        assert_eq!(
            search(targets, b"open git", b"open git"),
            vec![
                Hit { slot: 0, score: 4. },
                Hit {
                    slot: 1,
                    score: -1.
                },
                Hit { slot: 2, score: 3. },
            ]
        );
    }

    #[test]
    fn malformed_offsets_and_incomplete_groups_request_native_matching() {
        for name in [
            Name {
                end: usize::MAX,
                last: true,
            },
            Name { end: 0, last: true },
            Name {
                end: 1,
                last: false,
            },
        ] {
            assert_eq!(
                matches(&mut [b'a', b' '], &[name], b"", b"a", &mut [Hit::default()]),
                None
            );
        }
        assert_eq!(matches(&mut [], &[], b"", b"", &mut []), Some(0));
    }
}
