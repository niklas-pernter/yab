//! SwiftTerm lends a parser chunk and its fixed parameter slots. Leave the
//! streaming state machine in charge whenever the input is incomplete.
use super::{read, write};

#[repr(C)]
#[derive(Default, Debug, PartialEq)]
pub struct Csi {
    length: usize,
    count: usize,
    intermediate: usize,
    colons: u64,
    prefix: bool,
}

fn csi(bytes: &[u8], values: &mut [isize]) -> Option<Csi> {
    if !bytes.starts_with(b"\x1b[") || values.is_empty() {
        return None;
    }
    let first = *bytes.get(2)?;
    if first == b':' {
        return None;
    }
    let prefix = (b'<'..=b'?').contains(&first);
    let mut i = 2 + usize::from(prefix);
    let mut slot = 0;
    let mut number = 0;
    let mut colons = 0u64;
    // Keep both empty parameters and the distinction between : and ;.
    // The limit is the same as SwiftTerm's UInt16 parameter clamp.
    loop {
        match *bytes.get(i)? {
            digit @ b'0'..=b'9' => {
                number = (number * 10 + isize::from(digit - b'0')).min(u16::MAX as isize)
            }
            sep @ (b';' | b':') => {
                if slot + 1 >= values.len() || slot >= 63 {
                    return None;
                }
                if sep == b':' {
                    colons |= 1 << slot;
                }
                values[slot] = number;
                number = 0;
                slot += 1;
            }
            _ => break,
        }
        i += 1;
    }
    values[slot] = number;
    let intermediate = i;
    while matches!(bytes.get(i), Some(0x20..=0x2f)) {
        i += 1;
    }
    if !matches!(bytes.get(i), Some(0x40..=0x7e)) {
        return None;
    }
    Some(Csi {
        length: i + 1,
        count: slot + 1,
        intermediate,
        colons,
        prefix,
    })
}

/// # Safety
/// Lend size input bytes and capacity initialized, independent parameter
/// slots. With a zero length the parser is still at ESC with a single zero.
#[no_mangle]
pub unsafe extern "C" fn phantom_csi(
    input: *const u8,
    size: usize,
    parameters: *mut isize,
    capacity: usize,
) -> Csi {
    let values = unsafe { write(parameters, capacity) };
    match csi(unsafe { read(input, size) }, values) {
        Some(result) => result,
        None => {
            if let Some(first) = values.first_mut() {
                *first = 0;
            }
            Csi::default()
        }
    }
}

// OSC 7501. The host delivers the resulting record and controls its lifetime.
// No references to the input or decoded text survive this call.
fn trim(mut text: &[u8]) -> &[u8] {
    while matches!(text.first(), Some(9..=13 | 32)) {
        text = &text[1..]
    }
    while matches!(text.last(), Some(9..=13 | 32)) {
        text = &text[..text.len() - 1]
    }
    text
}

fn segment(text: &[u8]) -> bool {
    (1..=32).contains(&text.len())
        && text
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || b"_.+-".contains(c))
}

pub(super) fn valid_id(value: &[u8]) -> bool {
    value.len() <= 128
        && value
            .split(|&c| c == b'/')
            .enumerate()
            .all(|(i, s)| i < 8 && segment(s))
}

fn decode(bytes: &[u8], limit: usize) -> Option<Vec<u8>> {
    let n = bytes.iter().position(|&b| b == b'=').unwrap_or(bytes.len());
    let padding = bytes.len() - n;
    if n % 4 == 1
        || padding > 2
        || (padding > 0 && !bytes.len().is_multiple_of(4))
        || bytes[n..].iter().any(|&c| c != b'=')
    {
        return None;
    }
    let len = n * 6 / 8;
    if len > limit {
        return None;
    }
    let mut out = Vec::with_capacity(len);
    let mut bits = 0u16;
    let mut count = 0;
    for &c in &bytes[..n] {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = (bits << 6) | u16::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    if bits != 0
        || std::str::from_utf8(&out)
            .ok()?
            .chars()
            .any(char::is_control)
    {
        return None;
    }
    Some(out)
}

#[derive(Debug, Default)]
struct Report<'a> {
    id: &'a [u8],
    state: u8,
    kind: u8,
    progress: Option<u8>,
    app: Option<&'a [u8]>,
    title: Option<Vec<u8>>,
    message: Option<Vec<u8>>,
}

fn parse(input: &[u8]) -> Option<Report<'_>> {
    let mut report = Report::default();
    for pair in input.split(|&c| c == b':') {
        let Some(eq) = pair.iter().position(|&c| c == b'=') else {
            continue;
        };
        let key = trim(&pair[..eq]);
        if key.len() > 16 {
            return None;
        }
        if key.is_empty() || !key.iter().all(u8::is_ascii_lowercase) {
            continue;
        }
        let value = trim(&pair[eq + 1..]);
        // Validate every occurrence, including values later overwritten.
        // In particular a broken ID must never clear the root record.
        match key {
            b"msg" if value.len() > 2732 => return None,
            b"title" if value.len() > 256 => return None,
            b"app" if value.len() > 32 => return None,
            b"id" if !valid_id(value) => return None,
            _ => {}
        }
        if !value
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || b"_.,+/=-".contains(c))
        {
            continue;
        }
        match key {
            b"id" => report.id = value,
            b"title" => report.title = Some(decode(value, 192)?),
            b"msg" => report.message = Some(decode(value, 2048)?),
            b"app" => report.app = segment(value).then_some(value),
            b"state" => {
                report.state = match value {
                    b"idle" => 1,
                    b"working" => 2,
                    b"done" => 3,
                    b"blocked" => 4,
                    b"error" => 5,
                    b"clear" => 6,
                    _ => 0,
                }
            }
            b"kind" => {
                report.kind = match value {
                    b"permission" => 1,
                    b"question" => 2,
                    b"auth" => 3,
                    _ => 0,
                }
            }
            b"progress" => {
                report.progress = value
                    .iter()
                    .all(u8::is_ascii_digit)
                    .then(|| std::str::from_utf8(value).ok()?.parse::<u8>().ok())
                    .flatten()
                    .filter(|&v| v <= 100)
            }
            _ => {}
        }
    }
    if report.state == 0 {
        return None;
    }
    if report.state != 4 {
        report.kind = 0;
    }
    if !matches!(report.state, 2 | 4) {
        report.progress = None;
    }
    Some(report)
}

#[repr(C)]
#[derive(Default)]
pub struct Status {
    id: usize,
    app: isize,
    title: isize,
    message: isize,
    progress: isize,
    state: u8,
    kind: u8,
}

/// # Safety
/// Borrow size readable input bytes and capacity independent writable
/// bytes. A nonzero state indicates valid output packed in field order.
/// Length -1 distinguishes missing strings from empty ones.
#[no_mangle]
pub unsafe extern "C" fn phantom_status(
    input: *const u8,
    size: usize,
    out: *mut u8,
    capacity: usize,
) -> Status {
    let Some(report) = parse(unsafe { read(input, size) }) else {
        return Status::default();
    };
    let fields = [
        Some(report.id),
        report.app,
        report.title.as_deref(),
        report.message.as_deref(),
    ];
    let needed: usize = fields.iter().flatten().map(|b| b.len()).sum();
    if needed > capacity {
        return Status::default();
    }
    let mut offset = 0;
    for field in fields.iter().flatten().filter(|v| !v.is_empty()) {
        unsafe {
            std::ptr::copy_nonoverlapping(field.as_ptr(), out.add(offset), field.len());
        }
        offset += field.len();
    }
    let length = |i: usize| fields[i].map_or(-1, |b| b.len() as isize);
    Status {
        id: report.id.len(),
        app: length(1),
        title: length(2),
        message: length(3),
        progress: report.progress.map_or(-1, isize::from),
        state: report.state,
        kind: report.kind,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_prefix_clamped_values_intermediates_and_true_color() {
        let mut values = [0; 24];
        let input = b"\x1b[?12:2::99999999999999999999;3 qrest";
        let result = csi(input, &mut values).unwrap();
        assert_eq!(result.length, input.len() - 4);
        assert!(result.prefix);
        assert_eq!(result.count, 5);
        assert_eq!(&values[..5], &[12, 2, 0, 65535, 3]);
        assert_eq!(result.colons, 7);
        assert_eq!(&input[result.intermediate..result.length], b" q");
        let rgb = csi(b"\x1b[38:2::90:60:240;48;5;127m", &mut values).unwrap();
        assert_eq!(rgb.colons, 31);
        assert_eq!(&values[..rgb.count], &[38, 2, 0, 90, 60, 240, 48, 5, 127]);
    }

    #[test]
    fn partial_and_noncanonical_csi_leave_the_streaming_parser_ready() {
        let command = b"\x1b[32;1;2m";
        let mut values = [9; 24];
        for cut in 0..command.len() {
            let got =
                unsafe { phantom_csi(command.as_ptr(), cut, values.as_mut_ptr(), values.len()) };
            assert_eq!(got, Csi::default());
            assert_eq!(values[0], 0);
        }
        for bad in [
            b"\x1b[:1m".as_slice(),
            b"\x1b[2?m",
            b"\x1b[3\x08m",
            b"\x1b[1;2 \x80",
            b"\x1b]0;title\x07",
        ] {
            assert!(csi(bad, &mut values).is_none());
        }
        for n in 1..28 {
            let command = format!("\x1b[{}m", ";".repeat(n - 1));
            let got = csi(command.as_bytes(), &mut values);
            assert_eq!(got.map(|r| r.count), (n <= 24).then_some(n));
        }
    }

    #[test]
    fn invalid_ids_never_select_the_root_or_override_a_good_id() {
        for id in [
            "",
            "/bad",
            "bad/",
            "bad//name",
            "a/b/c/d/e/f/g/h/i",
            "bad!",
            "bad?",
            "bad=hi",
        ] {
            let report = format!("state=clear:id=one:id={id}");
            assert!(parse(report.as_bytes()).is_none(), "{id}");
        }
        assert_eq!(parse(b"state=clear").unwrap().state, 6);
        assert_eq!(
            parse(b"state=clear: id = abc/XYZ_1.2+test ").unwrap().id,
            b"abc/XYZ_1.2+test"
        );
        for report in [
            "state=invented",
            "state=done:abcdefghijklmnopq=0",
            "state=done:title=QQ=:title=QQ",
            "state=working:msg=AP8=",
            "state=blocked:msg=Cg==",
            "state=working:title=QZ",
            "state=working:msg=woA=",
            "state=working:title=4KCA=",
        ] {
            assert!(parse(report.as_bytes()).is_none(), "{report}");
        }
    }

    #[test]
    fn status_limits_and_conditional_fields() {
        let title = "QUFB".repeat(64);
        let text = "QUFB".repeat(682) + "QUE=";
        let valid =
            format!("state=blocked:kind=question:progress=0100:app=swift:title={title}:msg={text}");
        let report = parse(valid.as_bytes()).unwrap();
        assert_eq!(report.progress, Some(100));
        assert_eq!(report.kind, 2);
        assert_eq!(report.title.unwrap().len(), 192);
        assert_eq!(report.message.unwrap().len(), 2048);
        for more in [
            format!("state=working:title={title}Q"),
            format!("{valid}:msg={}QUFB", "QUFB".repeat(682)),
            format!("state=clear:app={}", "a".repeat(33)),
        ] {
            assert!(parse(more.as_bytes()).is_none());
        }
        for state in ["done", "idle", "error"] {
            let raw = format!("state={state}:kind=auth:progress=98:app=bad,name");
            let report = parse(raw.as_bytes()).unwrap();
            assert!(report.progress.is_none() && report.kind == 0 && report.app.is_none());
        }
        let report = parse(b"state=working:progress=101:msg=SGVsbG8:title=").unwrap();
        assert!(report.progress.is_none());
        assert_eq!(report.title, Some(vec![]));
        assert_eq!(report.message.unwrap(), b"Hello");
    }

    #[test]
    fn status_ffi_never_writes_beyond_the_available_buffer() {
        let raw = b"state=blocked:kind=auth:id=one:app=two:msg=SGVsbG8=:title=QQ";
        let mut out = [0u8; 14];
        let result = unsafe { phantom_status(raw.as_ptr(), raw.len(), out.as_mut_ptr(), 11) };
        assert_eq!(result.state, 0);
        assert_eq!(out, [0; 14]);
        let result = unsafe { phantom_status(raw.as_ptr(), raw.len(), out.as_mut_ptr(), 12) };
        assert_eq!(result.state, 4);
        assert_eq!(result.kind, 3);
        assert_eq!(&out, b"onetwoAHello\0\0");
    }
}
