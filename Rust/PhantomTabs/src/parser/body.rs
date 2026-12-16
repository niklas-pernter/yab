//! Bounded string commands. The strict OSC prefixes have smaller limits
//! and require an intact introducer and terminator even across PTY reads.
use crate::stream::scan;

const STATUS: &[u8] = b"7501;";
const RESUME: &[u8] = b"7577;";
pub(super) const MAX_STRING: usize = 65 * 1024 * 1024;
const RETAIN: usize = 1024 * 1024;

#[derive(Default)]
pub(super) struct Body {
    pub bytes: Vec<u8>,
    pub dropped: bool,
    pub ignored: bool,
    pub c1: bool,
    strict: Option<usize>,
    limit: usize,
}

impl Body {
    pub fn start(&mut self, limit: usize, c1: bool) {
        self.clear();
        self.limit = limit;
        self.c1 = c1;
    }

    pub fn clear(&mut self) {
        if self.dropped || self.bytes.capacity() > RETAIN {
            self.bytes = Vec::new();
        } else {
            self.bytes.clear();
        }
        self.dropped = false;
        self.ignored = false;
        self.strict = None;
        self.c1 = false;
    }

    pub fn strict(&self) -> bool {
        self.strict.is_some()
    }

    pub fn needs_st(&self) -> bool {
        !self.dropped && !self.ignored && self.strict() && !(self.c1 && self.strict == Some(7577))
    }

    pub fn continuation(&self) -> bool {
        for (n, &b) in self.bytes.iter().rev().take(3).enumerate() {
            match b {
                0x80..=0xbf => continue,
                0xc2..=0xdf => return n == 0,
                0xe0..=0xef => return n < 2,
                0xf0..=0xf4 => return true,
                _ => return false,
            }
        }
        false
    }

    // Even a rejected strict command must distinguish a UTF-8 continuation
    // from the C1 string terminator. Keep only its tail while discarding.
    fn tail(&mut self, data: &[u8]) {
        let end = &data[data.len().saturating_sub(4)..];
        let remove = self.bytes.len().saturating_sub(4 - end.len());
        self.bytes.drain(..remove);
        self.bytes.extend_from_slice(end);
    }

    pub fn append(&mut self, data: &[u8], osc: bool) {
        if data.is_empty() {
            return;
        }
        if self.dropped {
            if self.strict() {
                self.tail(data);
            }
            return;
        }
        // Recognize the prefix before allocating, even if the first read
        // ends partway through the command number.
        if osc && self.bytes.len() < 5 && data.len() >= 5 - self.bytes.len() {
            let mut prefix = [0; 5];
            let n = self.bytes.len();
            prefix[..n].copy_from_slice(&self.bytes);
            prefix[n..].copy_from_slice(&data[..5 - n]);
            match &prefix[..] {
                STATUS => {
                    self.strict = Some(7501);
                    self.limit = self.limit.min(4092);
                }
                RESUME => {
                    self.strict = Some(7577);
                    self.limit = self.limit.min(8197);
                }
                _ => {}
            }
        }
        if data.len() > self.limit.saturating_sub(self.bytes.len()) {
            self.dropped = true;
            if self.strict() {
                self.tail(data);
            } else {
                self.bytes = Vec::new();
            }
        } else {
            self.bytes.extend_from_slice(data);
        }
    }

    /// Return the length of the payload run and whether it ends with
    /// an unescaped C1 ST. APC uses only C0 boundaries in SwiftTerm.
    pub fn run(&mut self, data: &[u8], osc: bool) -> (usize, bool) {
        let mut pos = 0;
        while pos < data.len() {
            if !osc || (self.dropped && !self.strict()) {
                let n = scan::<0>(&data[pos..], 0);
                self.append(&data[pos..pos + n], osc);
                return (pos + n, false);
            }
            let n = scan::<2>(&data[pos..], 0x9c);
            self.append(&data[pos..pos + n], true);
            pos += n;
            if data.get(pos) != Some(&0x9c) {
                break;
            }
            if !(self.continuation() || (self.dropped && !self.strict())) {
                return (pos + 1, true);
            }
            self.append(&data[pos..pos + 1], true);
            pos += 1;
        }
        (pos, false)
    }

    pub fn command(&self, terminator: u8) -> Option<(isize, &[u8])> {
        if self.dropped || self.bytes.is_empty() {
            return None;
        }
        let mut pieces = self.bytes.splitn(2, |&b| b == b';');
        let number = pieces.next()?;
        if number.is_empty() {
            return None;
        }
        let mut code = 0isize;
        for &digit in number {
            if !digit.is_ascii_digit() {
                return None;
            }
            code = code.checked_mul(10)?.checked_add((digit - b'0') as isize)?;
        }
        match code {
            7501 | 7577 if self.ignored || self.strict != Some(code as usize) => return None,
            7577 if self.c1 || !matches!(terminator, 7 | 27) => return None,
            _ => {}
        }
        Some((code, pieces.next().unwrap_or_default()))
    }
}
