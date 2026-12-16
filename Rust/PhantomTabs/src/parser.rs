//! VT input for Phantom's native terminals. Consume a batch of text rows
//! or one command. No input pointer survives the call, and Swift can dispatch
//! synchronously without a Rust call on the stack during a nested feed.
mod body;
use super::{read, stream::scan, vt::csi};
use body::{Body, MAX_STRING};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum State {
    #[default]
    Ground,
    Escape,
    EscapeIntermediate,
    Csi,
    CsiParam,
    CsiIntermediate,
    CsiIgnore,
    Skip,
    Osc,
    Apc,
    Dcs,
    DcsParam,
    DcsIgnore,
    DcsIntermediate,
    DcsData,
    StrictEnd,
}

#[repr(C)]
#[derive(Debug, Default, PartialEq, Eq)]
enum Action {
    #[default]
    Pending,
    Print,
    Execute,
    Escape,
    Control,
    Hook,
    Data,
    Unhook,
    Osc,
    Apc,
    Invalid,
}

#[derive(Clone, Copy, Default, Debug)]
#[repr(C)]
struct PrintRun {
    length: usize,
    ascii: usize,
    ending: u8,
}

#[repr(C)]
#[derive(Default)]
pub struct Event {
    action: Action,
    terminator: u8,
    reset_before: bool,
    reset_after: bool,
    code: isize,
    bytes: *const u8,
    length: usize,
    parameters: *const isize,
    count: usize,
    colons: u64,
    runs: *const PrintRun,
}

impl Event {
    fn payload(mut self, action: Action, code: isize, bytes: &[u8]) -> Self {
        self.action = action;
        self.code = code;
        self.bytes = bytes.as_ptr();
        self.length = bytes.len();
        self
    }
}

#[derive(Default)]
pub struct Parser {
    state: State,
    body: Body,
    max_osc: usize,
    collect: Vec<u8>,
    values: [isize; 24],
    slot: usize,
    colons: u64,
    overflow: bool,
    delivered: bool,
    runs: [PrintRun; 32],
}

impl Parser {
    fn new(max_osc: usize) -> Self {
        Self {
            max_osc: max_osc.min(MAX_STRING),
            ..Self::default()
        }
    }

    fn clear(&mut self) {
        self.slot = 0;
        self.values[0] = 0;
        self.colons = 0;
        self.overflow = false;
        self.collect.clear();
    }

    fn parameter(&mut self, b: u8) {
        if self.overflow {
            return;
        }
        if b.is_ascii_digit() {
            let value = &mut self.values[self.slot];
            *value = (*value * 10 + isize::from(b - b'0')).min(u16::MAX as isize);
        } else if self.slot + 1 == self.values.len() {
            self.overflow = true;
        } else {
            if b == b':' {
                self.colons |= 1 << self.slot;
            }
            self.slot += 1;
            self.values[self.slot] = 0;
        }
    }

    fn dispatch(&self, mut event: Event, action: Action, b: u8) -> Event {
        // A hook with no parameters clears an obsolete DCS handler without
        // dispatching a truncated command to a new handler.
        if !self.overflow {
            event.parameters = self.values.as_ptr();
            event.count = self.slot + 1;
            event.colons = self.colons;
        }
        event.payload(action, b.into(), &self.collect)
    }

    fn string_end(&mut self, mut event: Event, b: u8, osc: bool) -> Event {
        event.terminator = b;
        event.reset_after = true;
        self.clear();
        self.state = if b == 27 {
            State::Escape
        } else {
            State::Ground
        };
        if osc && b == 27 && self.body.needs_st() {
            self.state = State::StrictEnd;
            return event;
        }
        self.delivered = true;
        if self.body.dropped || matches!(b, 0x18 | 0x1a) {
            return event;
        }
        if osc {
            if let Some((code, bytes)) = self.body.command(b) {
                return event.payload(Action::Osc, code, bytes);
            }
        } else if let Some((&command, data)) = self.body.bytes.split_first() {
            return event.payload(Action::Apc, command.into(), data);
        }
        event
    }

    fn finish(&mut self) {
        if self.delivered {
            self.body.clear();
            self.delivered = false;
        }
    }

    // Ground has no state transitions for text, LF or CR LF. Find both
    // text boundaries in one pass for plain output and stop at any other
    // control. Never delay a trailing CR to look at a future PTY read.
    fn print(&mut self, mut event: Event, input: &[u8], pos: &mut usize) -> Event {
        let start = *pos;
        for run in &mut self.runs {
            let tail = &input[*pos..];
            let ascii = scan::<3>(tail, 0);
            let length = if matches!(tail.get(ascii), Some(128..)) {
                ascii + 1 + scan::<0>(&tail[ascii + 1..], 0)
            } else {
                ascii
            };
            let ending = match &tail[length..] {
                [b'\n', ..] => 1,
                [b'\r', b'\n', ..] => 2,
                _ if length == 0 => break,
                _ => 0,
            };
            *run = PrintRun {
                length,
                ascii,
                ending,
            };
            event.count += 1;
            *pos += length + usize::from(ending);
            if ending == 0 || *pos == input.len() {
                break;
            }
        }
        event.action = Action::Print;
        event.runs = self.runs.as_ptr();
        event.length = *pos - start;
        event
    }

    fn next(&mut self, input: &[u8], pos: &mut usize) -> Event {
        use State::*;
        self.finish();
        let mut event = Event::default();
        // A feed can start inside an OSC/APC UTF-8 scalar. C1 bytes here
        // belong to the payload. 0x9c is handled by the run scanner.
        if *pos == 0 && matches!(self.state, Osc | Apc) {
            while let Some(&b) = input.get(*pos) {
                if !(0x80..0xa0).contains(&b)
                    || b == 0x9c
                    || !(self.body.dropped || self.body.strict() || self.body.continuation())
                {
                    break;
                }
                self.body.append(&input[*pos..*pos + 1], self.state == Osc);
                *pos += 1;
            }
        }
        while let Some(&b) = input.get(*pos) {
            let start = *pos;
            if self.state == Ground
                && (b >= 32 || b == b'\n' || (b == b'\r' && input.get(start + 1) == Some(&b'\n')))
            {
                return self.print(event, input, pos);
            }
            if self.state == StrictEnd {
                self.state = Escape;
                if b == b'\\' {
                    *pos += 1;
                    self.state = Ground;
                    self.delivered = true;
                    event.terminator = 27;
                    if let Some((code, bytes)) = self.body.command(27) {
                        return event.payload(Action::Osc, code, bytes);
                    }
                    return event;
                }
                // The pending ESC introduces the next command. Reprocess
                // this byte in Escape without losing it to a rejected OSC.
                self.body.clear();
            }
            *pos += 1;
            if matches!(self.state, Osc | Apc) {
                let osc = self.state == Osc;
                match b {
                    7 | 0x18 | 0x1a | 27 => return self.string_end(event, b, osc),
                    0..=31 if b != 0x19 => {
                        if osc && self.body.strict() {
                            while matches!(input.get(*pos), Some(0x80..=0x9b | 0x9d..=0x9f)) {
                                *pos += 1;
                            }
                            self.body.append(&input[start..*pos], true);
                        } else if osc {
                            self.body.ignored = true;
                        }
                        continue;
                    }
                    0x20..=0x7f | 0x9c | 0xa0..=0xff => {
                        let (length, ended) = self.body.run(&input[start..], osc);
                        *pos = start + length;
                        if ended {
                            return self.string_end(event, 0x9c, true);
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            if self.state == DcsData {
                match b {
                    27 | 0x9c => {
                        self.clear();
                        self.state = if b == 27 { Escape } else { Ground };
                        event.action = Action::Unhook;
                        event.reset_after = true;
                        return event;
                    }
                    0x7f => continue,
                    0..=0x18 | 0x1c..=0x7e | 0xa0..=0xff => {
                        while matches!(input.get(*pos), Some(0..=0x18 | 0x1c..=0x7e | 0xa0..=0xff))
                        {
                            *pos += 1;
                        }
                        event.action = Action::Data;
                        event.length = *pos - start;
                        return event;
                    }
                    _ => {}
                }
            }
            match b {
                27 | 0x9b | 0x90 => {
                    self.clear();
                    self.body.clear();
                    event.reset_before = true;
                    self.state = match b {
                        0x9b => Csi,
                        0x90 => Dcs,
                        _ => Escape,
                    };
                    if b == 27 && input.get(*pos) == Some(&b'[') {
                        if let Some(cmd) = csi(&input[start..], &mut self.values) {
                            *pos = start + cmd.length;
                            self.slot = cmd.count - 1;
                            self.colons = cmd.colons;
                            if cmd.prefix {
                                self.collect.push(input[start + 2]);
                            }
                            self.collect
                                .extend_from_slice(&input[start + cmd.intermediate..*pos - 1]);
                            self.state = Ground;
                            return self.dispatch(event, Action::Control, input[*pos - 1]);
                        }
                        self.values[0] = 0;
                    }
                    continue;
                }
                0x9d | 0x9f => {
                    self.state = if b == 0x9d { Osc } else { Apc };
                    self.body.start(
                        if self.state == Osc {
                            self.max_osc
                        } else {
                            MAX_STRING
                        },
                        true,
                    );
                    continue;
                }
                0x98 | 0x9e => {
                    self.state = Skip;
                    continue;
                }
                0x9c => {
                    self.state = Ground;
                    continue;
                }
                0x1a | 0x80..=0x9f => {
                    self.state = Ground;
                    event.action = Action::Execute;
                    event.code = b.into();
                    return event;
                }
                0..=0x18 | 0x1c..=0x1f => {
                    if !matches!(
                        self.state,
                        Dcs | DcsParam | DcsIntermediate | DcsIgnore | Skip
                    ) {
                        event.action = Action::Execute;
                        event.code = b.into();
                        return event;
                    }
                    continue;
                }
                0x7f => continue,
                _ => {}
            }
            match (self.state, b) {
                (Escape, b'[' | b'P') => {
                    self.clear();
                    event.reset_before = true;
                    self.state = if b == b'[' { Csi } else { Dcs };
                }
                (Escape, b']' | b'_') => {
                    self.state = if b == b']' { Osc } else { Apc };
                    self.body.start(
                        if self.state == Osc {
                            self.max_osc
                        } else {
                            MAX_STRING
                        },
                        false,
                    );
                }
                (Escape, b'X' | b'^') => self.state = Skip,
                (Skip, 0x20..=0x7e) | (DcsIgnore, 0x20..=0xff) => {}
                (Escape | EscapeIntermediate, 0x20..=0x2f) => {
                    self.state = EscapeIntermediate;
                    self.collect.push(b);
                }
                (Escape | EscapeIntermediate, 0x30..=0x7e) => {
                    self.state = Ground;
                    return self.dispatch(event, Action::Escape, b);
                }
                (CsiIgnore, 0x40..=0x7e) => self.state = Ground,
                (CsiIgnore, 0x20..=0xff) => {}
                (Csi | Dcs, 0x3c..=0x3f) => {
                    self.state = if self.state == Csi {
                        CsiParam
                    } else {
                        DcsParam
                    };
                    self.collect.push(b);
                }
                (Csi | CsiParam | Dcs | DcsParam, b'0'..=b'9' | b';') | (CsiParam, b':') => {
                    self.state = if matches!(self.state, Csi | CsiParam) {
                        CsiParam
                    } else {
                        DcsParam
                    };
                    self.parameter(b);
                }
                (Csi | CsiParam | CsiIntermediate, 0x20..=0x2f) => {
                    self.state = CsiIntermediate;
                    self.collect.push(b);
                }
                (Dcs | DcsParam | DcsIntermediate, 0x20..=0x2f) => {
                    self.state = DcsIntermediate;
                    self.collect.push(b);
                }
                (CsiParam | CsiIntermediate, 0x30..=0x3f) => self.state = CsiIgnore,
                (Dcs | DcsParam | DcsIntermediate, 0x30..=0x3f) => self.state = DcsIgnore,
                (Csi | CsiParam | CsiIntermediate, 0x40..=0x7e) => {
                    self.state = Ground;
                    if !self.overflow {
                        return self.dispatch(event, Action::Control, b);
                    }
                }
                (Dcs | DcsParam | DcsIntermediate, 0x40..=0x7e) => {
                    self.state = DcsData;
                    return self.dispatch(event, Action::Hook, b);
                }
                _ => {
                    self.state = Ground;
                    event.action = Action::Invalid;
                    event.code = b.into();
                    return event;
                }
            }
        }
        event
    }
}

#[no_mangle]
pub extern "C" fn phantom_parser_new(max_osc: usize) -> *mut Parser {
    Box::into_raw(Box::new(Parser::new(max_osc)))
}

/// # Safety
/// Release a handle returned by phantom_parser_new exactly once.
#[no_mangle]
pub unsafe extern "C" fn phantom_parser_free(parser: *mut Parser) {
    if !parser.is_null() {
        drop(unsafe { Box::from_raw(parser) });
    }
}

/// # Safety
/// Exclusive live parser and position, independent readable input. Event
/// pointers expire on the next call on this handle. Input stays with the host.
#[no_mangle]
pub unsafe extern "C" fn phantom_parser_next(
    parser: &mut Parser,
    data: *const u8,
    len: usize,
    position: &mut usize,
) -> Event {
    parser.next(unsafe { read(data, len) }, position)
}

/// After dispatching the last event, release completed large strings.
/// Incomplete commands remain available for the next read.
#[no_mangle]
pub extern "C" fn phantom_parser_finish(parser: &mut Parser) {
    parser.finish();
}

#[cfg(test)]
mod tests;
