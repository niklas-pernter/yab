//! The existing Session.Shape wire format. All variable-length data uses
//! checked spans into a flat buffer. Plain tabs have no side records.
mod decode;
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
    pub(super) fn span(start: usize, end: usize) -> Self {
        Self {
            start,
            length: end - start,
            present: true,
        }
    }

    fn get<T>(self, data: &[T]) -> Option<&[T]> {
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
    detail: usize,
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
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Split {
    pub(super) first: isize,
    pub(super) second: isize,
    pub(super) share: f64,
}

#[derive(Default)]
#[repr(C)]
struct Step {
    id: Text,
    name: Text,
    mark: Text,
    color: Text,
    open: u8,
}

#[derive(Default)]
#[repr(C)]
struct Said {
    text: Text,
    loud: bool,
    gone: bool,
}

#[derive(Default)]
#[repr(C)]
struct Live {
    source: Text,
    host: Text,
    query: Text,
    show: Text,
    hidden: Text,
    days: isize,
    has_days: bool,
}

#[derive(Default)]
#[repr(C)]
struct Mark {
    key: Text,
    words: Text,
    seen: Text,
    folder: Text,
    said: Said,
    heard: Said,
    came: f64,
    has_came: bool,
    yours: u8,
    moved: u8,
    news: u8,
}

#[derive(Default)]
#[repr(C)]
struct Detail {
    folder: Text,
    name: Text,
    search: Text,
    custom_mark: Text,
    mark: Text,
    color: Text,
    path: Text,
    open: u8,
    today: u8,
    ordinary: u8,
    linked: u8,
    feed: Live,
    live: Mark,
}

#[repr(C)]
#[derive(Default)]
pub struct Session {
    data: *const u8,
    size: usize,
    tabs: *const Entry,
    count: usize,
    pairs: *const Split,
    npairs: usize,
    details: *const Detail,
    ndetails: usize,
    steps: *const Step,
    nsteps: usize,
    items: *const Text,
    nitems: usize,
    active: isize,
    nothing: u8,
    has_pairs: bool,
}

#[derive(Default)]
struct Extra<'a> {
    details: &'a [Detail],
    steps: &'a [Step],
    items: &'a [Text],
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
    extra: Extra,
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
        if !t.url.present || !t.title.present {
            return None;
        }
        out.extend_from_slice(b"{\"url\":");
        quoted(&mut out, t.url.get(data)?);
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
                quoted(&mut out, text.get(data)?);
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
        if t.detail != 0 {
            extra.encode(&mut out, data, extra.details.get(t.detail - 1)?)?;
        }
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

impl Bytes {
    fn owned(bytes: Option<Vec<u8>>) -> Self {
        match bytes {
            Some(bytes) => Self {
                len: bytes.len(),
                data: Box::into_raw(bytes.into_boxed_slice()).cast::<u8>(),
            },
            None => Self {
                data: std::ptr::null_mut(),
                len: 0,
            },
        }
    }
}

impl Session {
    unsafe fn extra(&self) -> Extra<'_> {
        unsafe {
            Extra {
                details: read(self.details, self.ndetails),
                steps: read(self.steps, self.nsteps),
                items: read(self.items, self.nitems),
            }
        }
    }
}

// One deterministic byte string for the entire list. Unlike a hash this
// cannot suppress a change through a collision. Selection, title, URL,
// visit statistics and the per-window shared flag belong to the local page.
fn kept_marks(data: &[u8], tabs: &[Entry], extra: Extra) -> Option<Vec<u8>> {
    std::str::from_utf8(data).ok()?;
    let mut out = Vec::with_capacity(data.len());
    out.push(b'[');
    for (index, t) in tabs.iter().enumerate() {
        if index != 0 {
            out.push(b',');
        }
        out.extend_from_slice(b"{\"id\":");
        if t.id.present {
            quoted(&mut out, t.id.get(data)?);
        } else {
            out.extend_from_slice(b"null");
        }
        for (key, span) in [
            ("pin", t.pin),
            ("name", t.name),
            ("home", t.home),
            ("engine", t.engine),
        ] {
            field(&mut out, data, key, span)?;
        }
        flag(&mut out, "kept", t.kept)?;
        if t.detail != 0 {
            extra.encode(&mut out, data, extra.details.get(t.detail - 1)?)?;
        }
        out.push(b'}');
    }
    out.push(b']');
    Some(out)
}

/// # Safety
/// Borrow the view and all its buffers for the call. Free once with phantom_bytes_free.
#[no_mangle]
pub unsafe extern "C" fn phantom_kept_marks(view: &Session) -> Bytes {
    Bytes::owned(unsafe {
        kept_marks(
            read(view.data, view.size),
            read(view.tabs, view.count),
            view.extra(),
        )
    })
}

/// # Safety
/// Borrow the view and all pointed-to buffers for this call. Release the
/// return value once with phantom_bytes_free. No input references escape.
#[no_mangle]
pub unsafe extern "C" fn phantom_encode(view: &Session) -> Bytes {
    let values = unsafe {
        encode(
            read(view.data, view.size),
            read(view.tabs, view.count),
            view.active,
            view.nothing,
            read(view.pairs, view.npairs),
            view.has_pairs,
            view.extra(),
        )
    };
    Bytes::owned(values)
}

/// # Safety
/// Use only the original values from phantom_encode or phantom_kept_marks,
/// once all readers have finished.
#[no_mangle]
pub unsafe extern "C" fn phantom_bytes_free(bytes: Bytes) {
    if !bytes.data.is_null() {
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(bytes.data, bytes.len)) })
    }
}

fn field(out: &mut Vec<u8>, data: &[u8], key: &str, text: Text) -> Option<()> {
    if text.present {
        write!(out, ",\"{key}\":").ok()?;
        quoted(out, text.get(data)?);
    }
    Some(())
}

impl Extra<'_> {
    fn encode(&self, out: &mut Vec<u8>, data: &[u8], d: &Detail) -> Option<()> {
        for (key, span) in [
            ("folder", d.folder),
            ("folderName", d.name),
            ("folderSearch", d.search),
            ("customMark", d.custom_mark),
            ("folderMark", d.mark),
            ("folderColor", d.color),
        ] {
            field(out, data, key, span)?;
        }
        for (key, value) in [
            ("folderOpen", d.open),
            ("folderToday", d.today),
            ("folderOrdinaryToday", d.ordinary),
            ("folderLinked", d.linked),
        ] {
            flag(out, key, value)?;
        }
        if d.path.present {
            out.extend_from_slice(b",\"folderPath\":[");
            for (i, step) in d.path.get(self.steps)?.iter().enumerate() {
                if !step.name.present || !step.id.present {
                    return None;
                }
                if i != 0 {
                    out.push(b',');
                }
                out.extend_from_slice(b"{\"id\":");
                quoted(out, step.id.get(data)?);
                field(out, data, "name", step.name)?;
                field(out, data, "mark", step.mark)?;
                field(out, data, "color", step.color)?;
                flag(out, "open", step.open)?;
                out.push(b'}');
            }
            out.push(b']');
        }
        let live = &d.feed;
        if live.source.present {
            if !live.host.present || !live.show.present || !live.hidden.present {
                return None;
            }
            out.extend_from_slice(b",\"folderLive\":{\"source\":");
            quoted(out, live.source.get(data)?);
            field(out, data, "host", live.host)?;
            field(out, data, "query", live.query)?;
            if live.has_days {
                write!(out, ",\"days\":{}", live.days).ok()?;
            }
            for (key, span) in [("show", live.show), ("hidden", live.hidden)] {
                write!(out, ",\"{key}\":[").ok()?;
                for (i, text) in span.get(self.items)?.iter().enumerate() {
                    if !text.present {
                        return None;
                    }
                    if i != 0 {
                        out.push(b',');
                    }
                    quoted(out, text.get(data)?);
                }
                out.push(b']');
            }
            out.push(b'}');
        }
        let mark = &d.live;
        if mark.key.present {
            out.extend_from_slice(b",\"live\":{\"key\":");
            quoted(out, mark.key.get(data)?);
            field(out, data, "words", mark.words)?;
            field(out, data, "seen", mark.seen)?;
            field(out, data, "folder", mark.folder)?;
            flag(out, "yours", mark.yours)?;
            flag(out, "moved", mark.moved)?;
            flag(out, "news", mark.news)?;
            if mark.has_came {
                if !mark.came.is_finite() {
                    return None;
                }
                write!(out, ",\"came\":{:?}", mark.came).ok()?;
            }
            for (key, said) in [("said", &mark.said), ("heard", &mark.heard)] {
                if said.text.present {
                    write!(
                        out,
                        ",\"{key}\":{{\"loud\":{},\"gone\":{},\"text\":",
                        said.loud, said.gone
                    )
                    .ok()?;
                    quoted(out, said.text.get(data)?);
                    out.push(b'}');
                }
            }
            out.push(b'}');
        }
        Some(())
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
        let bytes = encode(b"\"\0\n\\a", &[entry], -2, 1, &[], true, Extra::default()).unwrap();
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
        assert!(encode(&[], &[entry], 0, 0, &[], false, Extra::default()).is_none());
        let split = Split {
            first: 0,
            second: 1,
            share: f64::NAN,
        };
        assert!(encode(&[], &[], 0, 0, &[split], true, Extra::default()).is_none());
        assert!(encode(&[], &[], 0, 3, &[], false, Extra::default()).is_none());
    }
}
