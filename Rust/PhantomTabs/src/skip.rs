//! Trusted URL skip syntax and transforms. The host retains source trust,
//! native regex matching, absolute URL and final destination checks.
use super::{read, storage::Text, write};
use std::collections::{HashMap, HashSet};

#[repr(C)]
#[derive(Default)]
pub struct Field {
    name: Text,
    value: Text,
}
#[repr(C)]
#[derive(Default)]
pub struct Line {
    pattern: Text,
    count: usize,
    exception: bool,
}

fn anchor(tail: &str) -> bool {
    let tail = tail.strip_prefix('~').unwrap_or(tail);
    let n = tail
        .bytes()
        .take_while(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
        .count();
    matches!(
        &tail[..n],
        "1p" | "3p"
            | "_"
            | "all"
            | "badfilter"
            | "beacon"
            | "cname"
            | "csp"
            | "css"
            | "denyallow"
            | "doc"
            | "document"
            | "domain"
            | "ehide"
            | "elemhide"
            | "empty"
            | "first-party"
            | "font"
            | "frame"
            | "from"
            | "genericblock"
            | "generichide"
            | "ghide"
            | "header"
            | "image"
            | "important"
            | "inline-font"
            | "inline-script"
            | "ipaddress"
            | "match-case"
            | "media"
            | "method"
            | "mp4"
            | "object"
            | "other"
            | "permissions"
            | "ping"
            | "popunder"
            | "popup"
            | "reason"
            | "redirect"
            | "redirect-rule"
            | "removeparam"
            | "replace"
            | "script"
            | "shide"
            | "specifichide"
            | "strict1p"
            | "strict3p"
            | "strict-first-party"
            | "strict-third-party"
            | "stylesheet"
            | "subdocument"
            | "third-party"
            | "to"
            | "top"
            | "uritransform"
            | "urlskip"
            | "urltransform"
            | "webrtc"
            | "websocket"
            | "xhr"
            | "xmlhttprequest"
    )
}

// A regex quantifier's comma stays inside the value.
fn next_option(tail: &str) -> bool {
    let text = tail.strip_prefix('~').unwrap_or(tail).as_bytes();
    let n = text
        .iter()
        .take_while(|&&b| b.is_ascii_lowercase() || matches!(b, b'1' | b'3' | b'-'))
        .count();
    if n > 0 {
        return matches!(text.get(n), None | Some(b',' | b'='));
    }
    let bars = text.iter().take_while(|&&b| b == b'_').count();
    bars > 0 && matches!(text.get(bars), None | Some(b','))
}
fn parts(line: &str, out: &mut [Field]) -> Option<Line> {
    if !line.is_ascii() {
        return None;
    }
    let exception = line.starts_with("@@");
    let marker = line
        .rmatch_indices('$')
        .find(|&(i, _)| anchor(&line[i + 1..]))?
        .0;
    let mut at = marker + 1;
    let mut count = 0;
    let mut found = false;
    while at < line.len() {
        let stop = line[at..].find([',', '=']).map_or(line.len(), |n| at + n);
        if at == stop {
            return None;
        }
        found |= &line[at..stop] == "urlskip";
        let field = out.get_mut(count)?;
        field.name = Text::span(at, stop);
        if line.as_bytes().get(stop) == Some(&b'=') {
            let start = stop + 1;
            let end = line[start..]
                .match_indices(',')
                .map(|(i, _)| start + i)
                .find(|&i| next_option(&line[i + 1..]))
                .unwrap_or(line.len());
            field.value = Text::span(start, end);
            at = end + 1;
        } else {
            field.value = Text::default();
            at = stop + 1;
        }
        count += 1;
    }
    found.then(|| Line {
        pattern: Text::span(if exception { 2 } else { 0 }, marker),
        count,
        exception,
    })
}

/// # Safety
/// A readable input and disjoint capacity writable option records.
#[no_mangle]
pub unsafe extern "C" fn phantom_skip_parts(
    bytes: *const u8,
    n: usize,
    out: *mut Field,
    capacity: usize,
) -> Line {
    let Ok(line) = std::str::from_utf8(unsafe { read(bytes, n) }) else {
        return Line::default();
    };
    parts(line, unsafe { write(out, capacity) }).unwrap_or_default()
}

#[repr(C)]
#[derive(Default)]
pub struct Step {
    value: Text,
    position: usize,
    kind: u8,
}

fn steps(text: &str, out: &mut [Step]) -> Option<usize> {
    if !text.is_ascii() {
        return None;
    }
    let mut at = 0;
    let mut count = 0;
    for word in text.split(' ') {
        let start = at;
        let end = start + word.len();
        at = end + 1;
        if word.is_empty() {
            continue;
        }
        let mut value = Text::default();
        let mut position = 0;
        let kind = match word {
            "#" => 0,
            "+https" => 1,
            "-base64" => 2,
            "-safebase64" => 3,
            "-uricomponent" => 4,
            "-blocked" => 5,
            _ if word.starts_with('&') => {
                let n = word[1..].bytes().take_while(u8::is_ascii_digit).count();
                position = word[1..1 + n].parse::<isize>().ok()?.try_into().ok()?;
                if position == 0 {
                    return None;
                }
                6
            }
            _ if word.starts_with('/') => {
                value = Text::span(start + 1, (end - 1).max(start + 1));
                7
            }
            _ if word.starts_with('?') => {
                value = Text::span(start + 1, end);
                8
            }
            _ => return None,
        };
        *out.get_mut(count)? = Step {
            kind,
            position,
            value,
        };
        count += 1;
    }
    Some(count)
}

/// # Safety
/// A readable input and disjoint capacity writable step records.
#[no_mangle]
pub unsafe extern "C" fn phantom_skip_steps(
    bytes: *const u8,
    n: usize,
    out: *mut Step,
    capacity: usize,
) -> usize {
    let Ok(line) = std::str::from_utf8(unsafe { read(bytes, n) }) else {
        return 0;
    };
    steps(line, unsafe { write(out, capacity) }).unwrap_or(0)
}

#[repr(C)]
pub struct Domain {
    slot: usize,
    end: usize,
    excluded: bool,
}

#[derive(Default)]
pub struct Index {
    global: Vec<usize>,
    allow: HashMap<String, Vec<usize>>,
    deny: HashMap<String, Vec<usize>>,
}

impl Index {
    fn build(bytes: &[u8], domains: &[Domain], rules: usize) -> Option<Self> {
        if !bytes.is_ascii() {
            return None;
        }
        let mut index = Self::default();
        let mut specific = HashSet::new();
        let mut start = 0;
        for d in domains {
            if d.slot >= rules {
                return None;
            }
            let key = std::str::from_utf8(bytes.get(start..d.end)?).ok()?;
            let table = if d.excluded {
                &mut index.deny
            } else {
                specific.insert(d.slot);
                &mut index.allow
            };
            table.entry(key.to_owned()).or_default().push(d.slot);
            start = d.end;
        }
        if start != bytes.len() {
            return None;
        }
        index.global = (0..rules).filter(|i| !specific.contains(i)).collect();
        Some(index)
    }

    fn candidates(&self, host: &str) -> Vec<usize> {
        let mut hits = self.global.clone();
        let mut off = HashSet::new();
        for suffix in
            std::iter::once(host).chain(host.match_indices('.').map(|(i, _)| &host[i + 1..]))
        {
            if let Some(allowed) = self.allow.get(suffix) {
                hits.extend_from_slice(allowed);
            }
            if let Some(denied) = self.deny.get(suffix) {
                off.extend(denied.iter().copied());
            }
        }
        hits.retain(|i| !off.contains(i));
        hits.sort_unstable();
        hits.dedup();
        hits
    }
}

/// # Safety
/// Borrow readable buffers. Release the returned immutable index once.
#[no_mangle]
pub unsafe extern "C" fn phantom_skip_index(
    bytes: *const u8,
    n: usize,
    domains: *const Domain,
    count: usize,
    rules: usize,
) -> *mut Index {
    unsafe { Index::build(read(bytes, n), read(domains, count), rules) }
        .map_or(std::ptr::null_mut(), |index| Box::into_raw(Box::new(index)))
}

/// # Safety
/// Release only a live index with no remaining readers, or null.
#[no_mangle]
pub unsafe extern "C" fn phantom_skip_free(index: *mut Index) {
    if !index.is_null() {
        drop(unsafe { Box::from_raw(index) });
    }
}

/// # Safety
/// An immutable live index, a readable host and disjoint writable slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_skip_candidates(
    index: *const Index,
    bytes: *const u8,
    n: usize,
    out: *mut usize,
    capacity: usize,
) -> usize {
    let Ok(host) = std::str::from_utf8(unsafe { read(bytes, n) }) else {
        return usize::MAX;
    };
    if !host.is_ascii() || index.is_null() {
        return usize::MAX;
    }
    let hits = unsafe { &*index }.candidates(host);
    if hits.len() > capacity {
        return usize::MAX;
    }
    unsafe { write(out, hits.len()) }.copy_from_slice(&hits);
    hits.len()
}

const FAILED: isize = -1;
const NATIVE: isize = -2;

// Form decoding tolerates malformed escapes and maps '+' to a space.
// URI components and the positional step's second decode are strict.
fn decode(bytes: &[u8], form: bool) -> Result<Vec<u8>, isize> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let b = bytes[at];
        if b == b'%' {
            if let Some([a, b]) = bytes.get(at + 1..at + 3) {
                if let (Some(high), Some(low)) =
                    (char::from(*a).to_digit(16), char::from(*b).to_digit(16))
                {
                    out.push((high * 16 + low) as u8);
                    at += 3;
                    continue;
                }
            }
            if !form {
                return Err(FAILED);
            }
        }
        out.push(if form && b == b'+' { b' ' } else { b });
        at += 1;
    }
    if !out.is_ascii() {
        return Err(NATIVE);
    }
    Ok(out)
}

fn query(text: &str, position: usize, name: &[u8]) -> Result<Vec<u8>, isize> {
    let query = text
        .split('#')
        .next()
        .and_then(|s| s.split_once('?'))
        .ok_or(FAILED)?
        .1;
    for (i, pair) in query.split('&').filter(|s| !s.is_empty()).enumerate() {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if position != 0 {
            if i + 1 == position {
                return decode(&decode(key.as_bytes(), true)?, false);
            }
        } else if decode(key.as_bytes(), true)? == name {
            let decoded = decode(value.as_bytes(), true)?;
            let mut out = Vec::with_capacity(decoded.len());
            for b in decoded {
                if b == b' ' {
                    out.extend_from_slice(b"%20");
                } else {
                    out.push(b);
                }
            }
            return Ok(out);
        }
    }
    Err(FAILED)
}

fn base64(text: &str, safe: bool) -> Result<Vec<u8>, isize> {
    let mut digits: Vec<_> = text
        .bytes()
        .filter(|b| !matches!(b, 9 | 10 | 12 | 13 | 32))
        .collect();
    if digits.len() % 4 == 0 {
        for _ in 0..2 {
            if digits.last() == Some(&b'=') {
                digits.pop();
            }
        }
    }
    if digits.len() % 4 == 1 {
        return Err(FAILED);
    }
    // Browser atob produces a Latin-1 string, not a UTF-8 interpretation.
    let mut out = String::with_capacity(digits.len());
    let mut bits = 0u32;
    let mut count = 0;
    for b in digits {
        let value = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'-' if safe => 62,
            b'_' if safe => 63,
            _ => return Err(FAILED),
        };
        bits = (bits << 6) | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push(char::from((bits >> count) as u8));
        }
    }
    Ok(out.into_bytes())
}

fn transform(kind: u8, position: usize, name: &[u8], input: &[u8]) -> Result<Vec<u8>, isize> {
    if !input.is_ascii() || !name.is_ascii() {
        return Err(NATIVE);
    }
    let text = std::str::from_utf8(input).map_err(|_| NATIVE)?;
    match kind {
        0 => Ok(text
            .split_once('#')
            .map_or("", |(_, s)| s)
            .as_bytes()
            .to_vec()),
        1 => {
            let rest = text
                .strip_prefix("https://")
                .or_else(|| text.strip_prefix("http://"))
                .unwrap_or(text);
            if rest
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                && rest[1..].starts_with("://")
            {
                return Err(FAILED);
            }
            Ok(format!("https://{rest}").into_bytes())
        }
        2 | 3 => base64(text, kind == 3),
        4 => decode(input, false),
        5 => Ok(input.to_vec()),
        6 if position != 0 => query(text, position, name),
        8 => query(text, 0, name),
        _ => Err(NATIVE),
    }
}

/// # Safety
/// Borrow readable parameter and input bytes and a disjoint writable
/// buffer of capacity bytes. A short output requests native processing.
#[no_mangle]
pub unsafe extern "C" fn phantom_skip_transform(
    kind: u8,
    position: usize,
    name: *const u8,
    name_size: usize,
    input: *const u8,
    n: usize,
    out: *mut u8,
    capacity: usize,
) -> isize {
    match unsafe { transform(kind, position, read(name, name_size), read(input, n)) } {
        Ok(value) if value.len() <= capacity => {
            unsafe { write(out, value.len()) }.copy_from_slice(&value);
            value.len() as isize
        }
        Ok(_) => NATIVE,
        Err(reason) => reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchor_and_option_delimiters_respect_regular_expressions() {
        let mut out: [Field; 6] = Default::default();
        let p=parts(r"@@||example.test/x$doc,to=go.example.test,urlskip=/x{0,2}(.*)$/ -uricomponent,match-case",&mut out).unwrap();
        assert!(p.exception);
        assert_eq!(p.count, 4);
        assert!(parts("example$doc,,urlskip=?x", &mut out).is_none());
        assert!(parts("example$doc,image", &mut out).is_none());
        assert!(parts("example$doc,urlskip=?x", &mut out[..1]).is_none());
        assert_eq!(
            parts("example$~3p,urlskip=?route,____", &mut out)
                .unwrap()
                .count,
            3
        );
    }

    #[test]
    fn parse_integer_prefix_and_reject_unknown_or_overflowing_steps() {
        let mut out: [Step; 6] = Default::default();
        assert_eq!(
            steps("   ?x   &02abc /(.*)/  +https -blocked ", &mut out),
            Some(5)
        );
        assert_eq!(out[1].position, 2);
        assert_eq!(out.map(|s| s.kind), [8, 6, 7, 1, 5, 0]);
        for text in ["-other", "&0", "&1 &-2", "&9223372036854775808"] {
            let mut out: [Step; 2] = Default::default();
            assert_eq!(steps(text, &mut out), None);
        }
    }

    #[test]
    fn host_suffix_hits_deduplicate_and_deny_overrides_in_original_order() {
        let mut bytes = Vec::new();
        let domains: Vec<_> = [
            (0, "example.test", false),
            (0, "test", false),
            (1, "private.example.test", true),
            (2, "example.test", false),
            (2, "private.example.test", true),
            (3, "other.test", false),
        ]
        .into_iter()
        .map(|(slot, domain, excluded)| {
            bytes.extend_from_slice(domain.as_bytes());
            Domain {
                slot,
                end: bytes.len(),
                excluded,
            }
        })
        .collect();
        let index = Index::build(&bytes, &domains, 5).unwrap();
        assert_eq!(index.candidates("example.test"), [0, 1, 2, 4]);
        assert_eq!(index.candidates("deep.private.example.test"), [0, 4]);
        assert_eq!(index.candidates("prefixedexample.test"), [0, 1, 4]);
        assert_eq!(index.candidates("other.test"), [0, 1, 3, 4]);
        assert_eq!(index.candidates(""), [1, 4]);
        assert!(Index::build(&bytes[..bytes.len() - 1], &domains, 5).is_none());
    }

    #[test]
    fn query_extracts_first_match_stops_at_hash_and_keeps_malformed_form_escapes() {
        let url = "https://example.test/?&&%75=https%3A%2F%2Fa.test%2Ffoo+bar%2B%z&u=second#?v=bad";
        assert_eq!(query(url, 0, b"u").unwrap(), b"https://a.test/foo%20bar+%z");
        assert_eq!(query(url, 0, b"v"), Err(FAILED));
        assert_eq!(
            query("http://x/?&&k=1&&http%253A%252F%252Fsite.test", 2, b"").unwrap(),
            b"http://site.test"
        );
        assert_eq!(query("http://x/?%C3%A9=value", 0, b"e"), Err(NATIVE));
        assert_eq!(decode(b"%xx", false), Err(FAILED));
        assert_eq!(decode(b"x+y", false).unwrap(), b"x+y");
    }

    #[test]
    fn transformations_preserve_latin_one_and_reject_invalid_padding_or_one_letter_schemes() {
        assert_eq!(base64(" _w= =\n", true).unwrap(), "ÿ".as_bytes());
        assert_eq!(base64("_w==", false), Err(FAILED));
        assert_eq!(base64("Z", false), Err(FAILED));
        assert_eq!(base64("YQ=", false), Err(FAILED));
        assert_eq!(
            transform(1, 0, b"", b"http://example.test").unwrap(),
            b"https://example.test"
        );
        assert_eq!(transform(1, 0, b"", b"x://example.test"), Err(FAILED));
        assert_eq!(
            transform(0, 0, b"", b"http://x/#one#two").unwrap(),
            b"one#two"
        );
    }
}
