//! Memory-only replay. Live output goes straight through. A reconnect
//! rebuilds display state without repeating bells, queries, clipboard writes,
//! hyperlinks, notifications or graphics payloads in the new view.
use std::collections::VecDeque;

const LIMIT: usize = 2 * 1024 * 1024;
const COMMAND: usize = 8192;

#[derive(Default, PartialEq)]
enum State {
    #[default]
    Ground,
    Escape,
    Csi,
    Charset,
    String,
    End,
}

#[derive(Default)]
pub struct Replay {
    bytes: VecDeque<u8>,
    command: Vec<u8>,
    state: State,
    overflow: bool,
}

impl Replay {
    fn keep(&mut self, bytes: &[u8]) {
        let tail = &bytes[bytes.len().saturating_sub(LIMIT)..];
        let trim = (self.bytes.len() + tail.len()).saturating_sub(LIMIT);
        self.bytes.drain(..trim);
        self.bytes.extend(tail);
    }

    fn finish(&mut self, display: bool) {
        if display && !self.overflow {
            let command = std::mem::take(&mut self.command);
            self.keep(&command);
            self.command = command;
        }
        self.command.clear();
        self.state = State::Ground;
        self.overflow = false;
    }

    fn osc(&self, terminator: usize) -> bool {
        if self.overflow || !self.command.starts_with(b"\x1b]") {
            return false;
        }
        let body = &self.command[2..self.command.len() - terminator];
        (body.starts_with(b"0;")
            || body.starts_with(b"2;")
            || (body.starts_with(b"7501;") && body != b"7501;?"))
            && !body.iter().any(|&b| b < 32 || b == 127)
            && std::str::from_utf8(body).is_ok()
    }

    pub fn record(&mut self, mut data: &[u8]) {
        use State::*;
        while let Some((&b, rest)) = data.split_first() {
            if self.state == Ground {
                let n = data
                    .iter()
                    .take_while(|&&c| c >= 32 || matches!(c, 8..=13))
                    .count();
                if n != 0 {
                    self.keep(&data[..n]);
                    data = &data[n..];
                    continue;
                }
            }
            data = rest;
            if self.command.len() < COMMAND {
                self.command.push(b);
            } else {
                self.overflow = true;
            }
            match self.state {
                Ground if b == 27 => self.state = Escape,
                Ground => self.finish(false),
                Escape => match b {
                    b'[' => self.state = Csi,
                    b']' | b'P' | b'_' | b'^' | b'X' => self.state = String,
                    b'(' | b')' | b'*' | b'+' => self.state = Charset,
                    _ => self.finish(b"78DEHM=>c".contains(&b)),
                },
                Charset => self.finish(b"0AB".contains(&b)),
                Csi if b.is_ascii_digit() || b"?;: ".contains(&b) => {}
                // Private keyboard and status requests can share a final
                // byte with a cursor command. Replay only private modes.
                Csi if self.command.contains(&b'?') => self.finish(matches!(b, b'h' | b'l')),
                Csi => self.finish(b"@ABCDEFGHILMPSTXZ\x60abdefghlmrsu".contains(&b)),
                String if b == 27 => self.state = End,
                String if b == 7 => self.finish(self.osc(1)),
                String if b == 24 || b == 26 => self.finish(false),
                String => {}
                End => self.finish(b == b'\\' && self.osc(2)),
            }
        }
    }

    pub fn snapshot(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.bytes.len() + self.command.len());
        // A bounded tail can begin inside a scalar or an escape. Start the
        // truncated transcript at a fresh row when one is available.
        let skip = if self.bytes.len() == LIMIT {
            self.bytes
                .iter()
                .position(|&b| b == b'\n')
                .filter(|&n| n < COMMAND)
                .map_or_else(
                    || self.bytes.iter().take_while(|&&b| b & 0xc0 == 0x80).count(),
                    |n| n + 1,
                )
        } else {
            0
        };
        bytes.extend(self.bytes.iter().skip(skip));
        // Standalone 8-bit C1 bytes could initiate another OSC or device
        // request. Preserve valid UTF-8 continuation bytes and a partial
        // scalar at the end that live data can still finish.
        let mut cursor = 0;
        while let Err(e) = std::str::from_utf8(&bytes[cursor..]) {
            let Some(length) = e.error_len() else { break };
            cursor += e.valid_up_to();
            bytes[cursor..cursor + length].fill(b'?');
            cursor += length;
        }
        // The remainder will arrive as live output. Do not lose the prefix
        // when the original attachment disappeared between two reads.
        if !self.overflow {
            bytes.extend_from_slice(&self.command);
        }
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_controls_keep_titles_colors_and_reports_but_never_repeat_actions() {
        let data = "a😃\x07\x1b[36mhi\x1b[0m\x1b]0;Title\x1b\\\x1b]7501;state=blocked\x07\x1b]7501;?\x07\x1b]52;c;YmFk\x07\x1b[6n\x1b[c\x1bP$qm\x1b\\\x1b_Gdata\x1b\\!\r\n";
        for split in 0..=data.len() {
            let mut r = Replay::default();
            r.record(&data.as_bytes()[..split]);
            r.record(&data.as_bytes()[split..]);
            assert_eq!(
                r.snapshot(),
                "a😃\x1b[36mhi\x1b[0m\x1b]0;Title\x1b\\\x1b]7501;state=blocked\x07!\r\n".as_bytes()
            );
        }
    }

    #[test]
    fn no_c1_or_private_keyboard_query_can_trigger_an_old_reply() {
        let mut r = Replay::default();
        r.record(b"\x9d52;c;YmFk\x07\x9b6n\x1b[?u\x1b[?1049h\xe2\x9c");
        assert_eq!(r.snapshot(), b"?52;c;YmFk?6n\x1b[?1049h\xe2\x9c");
        r.record(b"\x93");
        assert!(r.snapshot().ends_with("✓".as_bytes()));
    }

    #[test]
    fn bounded_rows_and_partial_next_command() {
        let mut r = Replay::default();
        r.record(&vec![b'a'; LIMIT + 17]);
        assert_eq!(r.bytes.len(), LIMIT);
        r.record(b"\r\nready\x1b[3");
        assert!(r.snapshot().ends_with(b"ready\x1b[3"));
        r.record(b"1m\x1b]52;");
        r.record(&vec![b'a'; LIMIT + 1]);
        assert!(r.command.len() <= COMMAND);
        r.record(b"\x07ok");
        assert!(r.snapshot().ends_with(b"ready\x1b[31mok"));
    }
}
