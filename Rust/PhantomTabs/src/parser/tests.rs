use super::*;

#[derive(Debug, PartialEq)]
struct Record {
    action: Action,
    code: isize,
    bytes: Vec<u8>,
    values: Vec<isize>,
    colons: u64,
    terminator: u8,
}

fn feed(parser: &mut Parser, data: &[u8], out: &mut Vec<Record>) {
    let mut i = 0;
    while i < data.len() {
        let start = i;
        let e = unsafe { phantom_parser_next(parser, data.as_ptr(), data.len(), &mut i) };
        assert!(start < i && i <= data.len());
        assert!(e.count <= 24);
        let bytes = match e.action {
            Action::Pending => continue,
            Action::Print | Action::Data => {
                let bytes = &data[i - e.length..i];
                if let Some(last) = out.last_mut().filter(|last| last.action == e.action) {
                    last.bytes.extend_from_slice(bytes);
                    continue;
                }
                bytes
            }
            _ => unsafe { read(e.bytes, e.length) },
        };
        out.push(Record {
            action: e.action,
            bytes: bytes.to_vec(),
            values: unsafe { read(e.parameters, e.count) }.to_vec(),
            colons: e.colons,
            code: e.code,
            terminator: e.terminator,
        });
    }
    phantom_parser_finish(parser);
}

fn chunks(input: &[u8], step: usize) -> Vec<Record> {
    let mut parser = Parser::new(MAX_STRING);
    let mut out = Vec::new();
    for data in input.chunks(step) {
        feed(&mut parser, data, &mut out);
    }
    out
}

#[test]
fn all_boundaries_keep_text_true_color_and_control_strings() {
    let input = b"start\x1b[38:2::1:2:3;0m\x1b[?25l\x1b[2 q\x1b(0\x1b]2;hello \xe2\x9c\x93\x9c\x1b]7501;state=working\x1b\\\x1b]7577;resume\x07\x1b_Ga=b;data\x1b\\\x1bP2;3$qm\x1b\\end";
    let all = chunks(input, input.len());
    for step in 1..input.len() {
        assert_eq!(chunks(input, step), all, "chunk {step}");
    }
    assert_eq!(all[1].values, [38, 2, 0, 1, 2, 3, 0]);
    assert_eq!(all[1].colons, 31);
    assert_eq!(all[2].bytes, b"?");
    assert_eq!(all[3].bytes, b" ");
    assert_eq!(all[4].action, Action::Escape);
    assert_eq!(all[5].bytes, "hello ✓".as_bytes());
    assert_eq!(all[5].terminator, 0x9c);
    assert_eq!(all[6].code, 7501);
    assert_eq!(all[7].code, 7577);
    assert_eq!(all[8].action, Action::Apc);
    assert_eq!(all[8].bytes, b"a=b;data");
    assert_eq!(all[10].action, Action::Hook);
    assert_eq!(all[10].values, [2, 3]);
    assert_eq!(all[11].bytes, b"m");
    assert_eq!(all[12].action, Action::Unhook);
    assert_eq!(all.last().unwrap().bytes, b"end");
}

#[test]
fn invalid_agent_framing_drops_only_the_report() {
    for input in [
        &b"\x1b]7501;state=done\x1b[2Jok"[..],
        b"\x1b]7501;state=done\x18ok",
        b"\x1b]7577;resume\x1aok",
        b"\x1b]7577;resume\x9cok",
        b"\x1b]75\x0001;state=done\x07ok",
        b"\x1b]07501;state=done\x07ok",
        b"\x1b]9999999999999999999999999;x\x07ok",
    ] {
        for size in 1..=input.len() {
            let rows = chunks(input, size);
            assert!(rows.iter().all(|r| r.action != Action::Osc));
            assert_eq!(rows.last().unwrap().bytes, b"ok");
            if input.ends_with(b"[2Jok") {
                assert_eq!(rows[0].values, [2]);
            }
        }
    }
}

#[test]
fn limits_apply_before_allocating_and_keep_alignment_on_utf8() {
    for (code, max) in [(7501, 4087), (7577, 8192)] {
        let good = format!("\x1b]{code};{}\x07", "a".repeat(max));
        assert_eq!(chunks(good.as_bytes(), 1)[0].bytes.len(), max);
        let mut parser = Parser::new(MAX_STRING);
        let mut out = vec![];
        feed(&mut parser, format!("\x1b]{code};").as_bytes(), &mut out);
        feed(&mut parser, &vec![b'a'; 200_000], &mut out);
        assert!(parser.body.dropped && parser.body.bytes.len() <= 4);
        assert!(parser.body.bytes.capacity() < 100);
        feed(&mut parser, b"\xe2\x9c\x93hidden\x9cvisible", &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].bytes, b"visible");
    }
    let mut parser = Parser::new(4);
    let mut out = vec![];
    feed(&mut parser, b"\x1b]2;123\x07\x1b]2;ok\x07", &mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].bytes, b"ok");
}

#[test]
fn extra_parameters_drop_a_command_but_allow_the_next() {
    let input = format!("\x1b[{}1m\x1b[9999999999999;1m", ";".repeat(24));
    let rows = chunks(input.as_bytes(), 1);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].values, [65535, 1]);
}

#[test]
fn every_byte_makes_progress_from_each_state() {
    use State::*;
    for state in [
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
    ] {
        for b in 0..=255 {
            let mut parser = Parser::new(64);
            parser.state = state;
            feed(&mut parser, &[b], &mut vec![]);
        }
    }
}
