//! GitHub PR links in terminal text and OSC 8 hyperlinks. Keep only a
//! bounded candidate across reads, never the transcript or query string.
use crate::read;
const PREFIX: &[u8] = b"https://github.com/";

#[derive(Default, Clone, Copy)]
enum Mode {
    #[default]
    Text,
    Escape,
    Csi,
    Osc,
    Eight,
    Parameters,
    Link,
    Hidden,
    End,
}

#[derive(Default)]
pub struct Pulls {
    mode: Mode,
    word: Vec<u8>,
    blocked: bool,
}

fn valid(path: &[u8]) -> bool {
    let mut pieces = path.split(|&c| c == b'/');
    let (Some(owner), Some(repo), Some(b"pull"), Some(number), None) = (
        pieces.next(),
        pieces.next(),
        pieces.next(),
        pieces.next(),
        pieces.next(),
    ) else {
        return false;
    };
    (1..=39).contains(&owner.len())
        && !owner.starts_with(b"-")
        && !owner.ends_with(b"-")
        && owner
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
        && (1..=100).contains(&repo.len())
        && !matches!(repo, b"." | b"..")
        && repo
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(b))
        && (1..=10).contains(&number.len())
        && number[0] != b'0'
        && number.iter().all(u8::is_ascii_digit)
}

impl Pulls {
    fn boundary(&mut self, emit: &mut impl FnMut(&[u8])) {
        if self.word.len() > PREFIX.len() && valid(&self.word[PREFIX.len()..]) {
            emit(&self.word);
        }
        self.word.clear();
        self.blocked = false;
    }

    fn text(&mut self, b: u8, emit: &mut impl FnMut(&[u8])) {
        if b.is_ascii_whitespace() || b"()[]{}<>\"'\x60,;|*".contains(&b) {
            self.boundary(emit);
            return;
        }
        if self.blocked {
            return;
        }
        let i = self.word.len();
        if i < PREFIX.len() {
            if b.eq_ignore_ascii_case(&PREFIX[i]) {
                self.word.push(PREFIX[i]);
            } else {
                self.word.clear();
                self.blocked = true;
            }
            return;
        }
        // Strip subpages, queries and fragments. Do not follow nested URLs.
        if matches!(b, b'/' | b'?' | b'#' | b'.' | b':')
            && self.word.last().is_some_and(u8::is_ascii_digit)
            && valid(&self.word[PREFIX.len()..])
        {
            self.boundary(emit);
            self.blocked = true;
        } else if i < 192 && (b.is_ascii_alphanumeric() || b"/._-".contains(&b)) {
            self.word.push(b);
        } else {
            self.word.clear();
            self.blocked = true;
        }
    }

    fn feed(&mut self, bytes: &[u8], mut emit: impl FnMut(&[u8])) {
        use Mode::*;
        for &b in bytes {
            self.mode = match (self.mode, b) {
                (Text | Link, 0x1b) => {
                    self.boundary(&mut emit);
                    if matches!(self.mode, Link) {
                        End
                    } else {
                        Escape
                    }
                }
                (Text | Link, 7) => {
                    self.boundary(&mut emit);
                    Text
                }
                (Text | Link, _) => {
                    self.text(b, &mut emit);
                    self.mode
                }
                (Escape, b'[') => Csi,
                (Escape, b']') => Osc,
                (Escape, b'P' | b'_' | b'^' | b'X') => Hidden,
                (Escape, _) | (Csi, 0x40..=0x7e) => Text,
                (Csi, _) => Csi,
                (_, 7) | (End, b'\\') => Text,
                (_, 0x1b) => End,
                (Osc, b'8') => Eight,
                (Eight, b';') => Parameters,
                (Parameters, b';') => Link,
                (Parameters, _) => Parameters,
                _ => Hidden,
            }
        }
    }
}

#[no_mangle]
pub extern "C" fn phantom_pulls_new() -> *mut Pulls {
    Box::into_raw(Box::new(Pulls::default()))
}

/// # Safety
/// Release one live scanner after its final read.
#[no_mangle]
pub unsafe extern "C" fn phantom_pulls_free(scanner: *mut Pulls) {
    if !scanner.is_null() {
        drop(unsafe { Box::from_raw(scanner) });
    }
}

/// # Safety
/// Exclusively borrow the scanner and lend the input for this call. The
/// callback must copy the canonical URL before returning and never reenter.
#[no_mangle]
pub unsafe extern "C" fn phantom_pulls_feed(
    scanner: &mut Pulls,
    bytes: *const u8,
    size: usize,
    context: *mut std::ffi::c_void,
    emit: extern "C" fn(*mut std::ffi::c_void, *const u8, usize),
) {
    scanner.feed(unsafe { read(bytes, size) }, |url| {
        emit(context, url.as_ptr(), url.len())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_links_and_styled_output_strip_subpages_and_queries() {
        let a = "https://github.com/org/my.repo-1/pull/345";
        let b = "https://github.com/org-2/my_repo/pull/6";
        let sample = format!("\x1b[32m{a}/files#diff-a\x1b[0m\r\n\x1b]8;id=1;{b}?key=ignored\x1b\\Review\x1b]8;;\x1b\\ [PR]({a}).\n");
        for width in 1..=sample.len() {
            let mut scanner = Pulls::default();
            let mut found = Vec::new();
            for part in sample.as_bytes().chunks(width) {
                scanner.feed(part, |bytes| found.push(bytes.to_vec()));
            }
            assert_eq!(found, [a.as_bytes(), b.as_bytes(), a.as_bytes()]);
        }
    }

    #[test]
    fn rejects_other_hosts_hidden_commands_and_invalid_ids() {
        let mut scanner = Pulls::default();
        for text in [
            "http://github.com/o/r/pull/1",
            "https://github.com.fake/o/r/pull/2",
            "https://github.com@evil.test/o/r/pull/3",
            "https://evil.test/?url=https://github.com/o/r/pull/1",
            "https://github.com/o/../pull/1",
            "https://github.com/o/r/issues/2",
            "https://github.com/o/r/pull/0",
            "https://github.com/o/r/pull/12x",
            "\x1b]52;c;https://github.com/o/r/pull/1\x07",
            "\x1bP https://github.com/o/r/pull/1 \x1b\\",
        ] {
            scanner.feed(format!("{text}\n").as_bytes(), |_| {
                panic!("accepted {text}")
            });
        }
        scanner.feed(b"https://github.com/o/r/pull/123", |_| {
            panic!("premature match")
        });
        let mut found = Vec::new();
        scanner.feed(b"4\n", |url| found.extend_from_slice(url));
        assert_eq!(found, b"https://github.com/o/r/pull/1234");
    }
}
