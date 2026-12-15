//! Write the existing Session.Shape JSON schema. Complex folder/live records
//! are encoded by Codable. UTF-8 and all offsets belong to a single call.
use super::read;
use std::io::Write;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Text {
    start: usize,
    length: usize,
    present: bool,
}
impl Text {
    fn bytes(self, data: &[u8]) -> Option<&[u8]> {
        data.get(self.start..self.start.checked_add(self.length)?)
    }
}

#[repr(C)]
#[derive(Default)]
pub struct Entry {
    url: Text,
    title: Text,
    pin: Text,
    name: Text,
    id: Text,
    home: Text,
    home_title: Text,
    engine: Text,
    raw: Text,
    seen: f64,
    depth: f64,
    visits: isize,
    has_seen: bool,
    has_depth: bool,
    has_visits: bool,
    kept: u8,
    shared: u8,
}
#[repr(C)]
pub struct Split {
    first: isize,
    second: isize,
    share: f64,
}

fn quoted(out: &mut Vec<u8>, text: &[u8]) {
    out.push(b'"');
    let mut start = 0;
    for (i, &b) in text.iter().enumerate() {
        if b >= 32 && b != b'\\' && b != b'"' {
            continue;
        }
        out.extend_from_slice(&text[start..i]);
        if b >= 32 {
            out.extend_from_slice(&[b'\\', b]);
        } else {
            const HEX: &[u8] = b"0123456789abcdef";
            out.extend_from_slice(br"\u00");
            out.push(HEX[(b >> 4) as usize]);
            out.push(HEX[(b & 15) as usize]);
        }
        start = i + 1;
    }
    out.extend_from_slice(&text[start..]);
    out.push(b'"');
}

fn flag(out: &mut Vec<u8>, key: &str, value: u8) -> Option<()> {
    match value {
        0 => {}
        1 | 2 => write!(out, ",\"{key}\":{}", value == 2).ok()?,
        _ => return None,
    }
    Some(())
}

fn encode(
    data: &[u8],
    tabs: &[Entry],
    active: isize,
    nothing: u8,
    pairs: &[Split],
    has_pairs: bool,
) -> Option<Vec<u8>> {
    std::str::from_utf8(data).ok()?;
    let mut out = Vec::with_capacity(data.len());
    write!(&mut out, "{{\"active\":{active}").ok()?;
    flag(&mut out, "nothingInFront", nothing)?;
    if has_pairs {
        out.extend_from_slice(b",\"pairs\":[");
        for (i, p) in pairs.iter().enumerate() {
            if !p.share.is_finite() {
                return None;
            }
            if i > 0 {
                out.push(b',');
            }
            write!(
                &mut out,
                "{{\"first\":{},\"second\":{},\"share\":{:?}}}",
                p.first, p.second, p.share
            )
            .ok()?;
        }
        out.push(b']');
    }
    out.extend_from_slice(b",\"tabs\":[");
    for (i, t) in tabs.iter().enumerate() {
        if i > 0 {
            out.push(b',');
        }
        if t.raw.present {
            // Only the host's typed JSONEncoder output reaches this branch.
            out.extend_from_slice(t.raw.bytes(data)?);
            continue;
        }
        if !t.url.present || !t.title.present {
            return None;
        }
        out.extend_from_slice(b"{\"url\":");
        quoted(&mut out, t.url.bytes(data)?);
        for (key, text) in [
            ("title", t.title),
            ("pin", t.pin),
            ("name", t.name),
            ("id", t.id),
            ("home", t.home),
            ("homeTitle", t.home_title),
            ("engine", t.engine),
        ] {
            if text.present {
                write!(&mut out, ",\"{key}\":").ok()?;
                quoted(&mut out, text.bytes(data)?);
            }
        }
        for (key, has, value) in [
            ("depth", t.has_depth, t.depth),
            ("seen", t.has_seen, t.seen),
        ] {
            if has {
                if !value.is_finite() {
                    return None;
                }
                write!(&mut out, ",\"{key}\":{value:?}").ok()?;
            }
        }
        if t.has_visits {
            write!(&mut out, ",\"visits\":{}", t.visits).ok()?;
        }
        flag(&mut out, "kept", t.kept)?;
        flag(&mut out, "shared", t.shared)?;
        out.push(b'}');
    }
    out.extend_from_slice(b"]}");
    Some(out)
}

#[repr(C)]
pub struct Bytes {
    data: *mut u8,
    len: usize,
}

/// # Safety
/// Lend size bytes, count entries, npairs split records. Release the returned
/// allocation exactly once with phantom_bytes_free. No input pointers escape.
#[no_mangle]
pub unsafe extern "C" fn phantom_encode(
    data: *const u8,
    size: usize,
    tabs: *const Entry,
    count: usize,
    active: isize,
    nothing: u8,
    pairs: *const Split,
    npairs: usize,
    has_pairs: bool,
) -> Bytes {
    let values = unsafe {
        encode(
            read(data, size),
            read(tabs, count),
            active,
            nothing,
            read(pairs, npairs),
            has_pairs,
        )
    };
    match values {
        None => Bytes {
            data: std::ptr::null_mut(),
            len: 0,
        },
        Some(bytes) => Bytes {
            len: bytes.len(),
            data: Box::into_raw(bytes.into_boxed_slice()).cast::<u8>(),
        },
    }
}

/// # Safety
/// Use only the unmodified pointer and length returned by phantom_encode,
/// once all readers have finished.
#[no_mangle]
pub unsafe extern "C" fn phantom_bytes_free(bytes: Bytes) {
    if !bytes.data.is_null() {
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(bytes.data, bytes.len)) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn escapes_control_bytes_and_preserves_optional_false() {
        let text = Text {
            start: 0,
            length: 5,
            present: true,
        };
        let entry = Entry {
            url: text,
            title: text,
            shared: 1,
            kept: 2,
            ..Entry::default()
        };
        let bytes = encode(b"\"\0\n\\a", &[entry], -2, 1, &[], true).unwrap();
        assert_eq!(bytes,br#"{"active":-2,"nothingInFront":false,"pairs":[],"tabs":[{"url":"\"\u0000\u000a\\a","title":"\"\u0000\u000a\\a","kept":true,"shared":false}]}"#);
    }

    #[test]
    fn malformed_spans_and_nonfinite_numbers_fall_back() {
        let text = Text {
            start: usize::MAX,
            length: 2,
            present: true,
        };
        let entry = Entry {
            url: text,
            title: text,
            ..Entry::default()
        };
        assert!(encode(&[], &[entry], 0, 0, &[], false).is_none());
        let split = Split {
            first: 0,
            second: 1,
            share: f64::NAN,
        };
        assert!(encode(&[], &[], 0, 0, &[split], true).is_none());
        assert!(encode(&[], &[], 0, 3, &[], false).is_none());
    }
}
