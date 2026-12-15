//! Read only the schema emitted by Session.Shape. No arbitrary JSON tree,
//! recursive skipping, or partial results. Unexpected keys, duplicates,
//! unsupported number forms and future schemas go back to Codable.
use super::{read, Detail, Entry, Live, Mark, Said, Session, Split, Step, Text};

#[derive(Default)]
pub struct Decoded {
    bytes: Vec<u8>,
    tabs: Vec<Entry>,
    pairs: Vec<Split>,
    details: Vec<Detail>,
    steps: Vec<Step>,
    items: Vec<Text>,
    active: isize,
    nothing: u8,
    has_pairs: bool,
}

impl Decoded {
    fn view(&self) -> Session {
        Session {
            data: self.bytes.as_ptr(),
            size: self.bytes.len(),
            tabs: self.tabs.as_ptr(),
            count: self.tabs.len(),
            pairs: self.pairs.as_ptr(),
            npairs: self.pairs.len(),
            details: self.details.as_ptr(),
            ndetails: self.details.len(),
            steps: self.steps.as_ptr(),
            nsteps: self.steps.len(),
            items: self.items.as_ptr(),
            nitems: self.items.len(),
            active: self.active,
            nothing: self.nothing,
            has_pairs: self.has_pairs,
        }
    }
}

struct Reader<'a> {
    input: &'a [u8],
    row: Decoded,
}

fn span(start: usize, end: usize) -> Text {
    Text {
        start,
        length: end - start,
        present: true,
    }
}

impl<'a> Reader<'a> {
    fn space(&mut self) {
        while matches!(self.input.first(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.input = &self.input[1..];
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        if self.input.first() != Some(&c) {
            return false;
        }
        self.input = &self.input[1..];
        true
    }

    fn array(&mut self, mut element: impl FnMut(&mut Self) -> Option<()>) -> Option<()> {
        self.eat(b'[').then_some(())?;
        self.space();
        if self.eat(b']') {
            return Some(());
        }
        loop {
            element(self)?;
            self.space();
            if self.eat(b']') {
                return Some(());
            }
            self.eat(b',').then_some(())?;
            self.space();
        }
    }

    fn object(&mut self, mut field: impl FnMut(&mut Self, &'a str) -> Option<()>) -> Option<()> {
        self.eat(b'{').then_some(())?;
        // The largest object is a tab. Bound temporary storage independently
        // of the input and leave duplicate key resolution to the host.
        let mut seen = [""; 32];
        for i in 0..seen.len() {
            self.space();
            self.eat(b'"').then_some(())?;
            let end = self.input.iter().take(32).position(|&c| c == b'"')?;
            let key = std::str::from_utf8(&self.input[..end]).ok()?;
            if seen[..i].contains(&key) {
                return None;
            }
            seen[i] = key;
            self.input = &self.input[end + 1..];
            self.space();
            self.eat(b':').then_some(())?;
            self.space();
            field(self, key)?;
            self.space();
            if self.eat(b'}') {
                return Some(());
            }
            self.eat(b',').then_some(())?;
        }
        None
    }

    fn hex(&mut self) -> Option<u32> {
        let mut value = 0;
        for &b in self.input.get(..4)? {
            value = value * 16 + (b as char).to_digit(16)?;
        }
        self.input = &self.input[4..];
        Some(value)
    }

    fn string(&mut self) -> Option<Text> {
        self.eat(b'"').then_some(())?;
        let start = self.row.bytes.len();
        loop {
            let i = self
                .input
                .iter()
                .position(|&b| b == b'"' || b == b'\\' || b < 32)?;
            self.row.bytes.extend_from_slice(&self.input[..i]);
            self.input = &self.input[i..];
            if self.eat(b'"') {
                return Some(span(start, self.row.bytes.len()));
            }
            self.eat(b'\\').then_some(())?;
            let (&escaped, rest) = self.input.split_first()?;
            self.input = rest;
            let b = match escaped {
                b'"' | b'\\' | b'/' => escaped,
                b'b' => 8,
                b'f' => 12,
                b'n' => 10,
                b'r' => 13,
                b't' => 9,
                b'u' => {
                    let mut code = self.hex()?;
                    if (0xd800..=0xdbff).contains(&code) {
                        self.input = self.input.strip_prefix(br"\u")?;
                        let lo = self.hex()?;
                        if !(0xdc00..=0xdfff).contains(&lo) {
                            return None;
                        }
                        code = 0x10000 + ((code - 0xd800) << 10) + lo - 0xdc00;
                    }
                    let mut buf = [0; 4];
                    self.row
                        .bytes
                        .extend_from_slice(char::from_u32(code)?.encode_utf8(&mut buf).as_bytes());
                    continue;
                }
                _ => return None,
            };
            self.row.bytes.push(b);
        }
    }

    fn digits(&mut self) -> Option<()> {
        let begin = self.input.len();
        while self.input.first().is_some_and(u8::is_ascii_digit) {
            self.input = &self.input[1..];
        }
        (begin != self.input.len()).then_some(())
    }

    fn number(&mut self, float: bool) -> Option<&'a str> {
        let input = self.input;
        self.eat(b'-');
        if !self.eat(b'0') {
            self.digits()?;
        }
        if float {
            if self.eat(b'.') {
                self.digits()?;
            }
            if self.eat(b'e') || self.eat(b'E') {
                if !self.eat(b'+') {
                    self.eat(b'-');
                }
                self.digits()?;
            }
        }
        std::str::from_utf8(&input[..input.len() - self.input.len()]).ok()
    }

    fn integer(&mut self) -> Option<isize> {
        self.number(false)?.parse().ok()
    }

    fn double(&mut self) -> Option<f64> {
        let text = self.number(true)?;
        let value = text.parse::<f64>().ok()?;
        // Some decoders reject underflow. Let the original reader decide.
        if value == 0.0
            && text
                .bytes()
                .take_while(|&b| b != b'e' && b != b'E')
                .any(|b| matches!(b, b'1'..=b'9'))
        {
            return None;
        }
        value.is_finite().then_some(value)
    }

    fn flag(&mut self) -> Option<u8> {
        if let Some(rest) = self.input.strip_prefix(b"true") {
            self.input = rest;
            Some(2)
        } else {
            self.input = self.input.strip_prefix(b"false")?;
            Some(1)
        }
    }

    fn strings(&mut self) -> Option<Text> {
        let start = self.row.items.len();
        self.array(|r| {
            let value = r.string()?;
            r.row.items.push(value);
            Some(())
        })?;
        Some(span(start, self.row.items.len()))
    }

    fn path(&mut self) -> Option<Text> {
        let start = self.row.steps.len();
        self.array(|r| {
            let mut s = Step::default();
            r.object(|r, k| {
                match k {
                    "id" => s.id = r.string()?,
                    "name" => s.name = r.string()?,
                    "open" => s.open = r.flag()?,
                    "color" => s.color = r.string()?,
                    "mark" => s.mark = r.string()?,
                    _ => return None,
                }
                Some(())
            })?;
            if !s.name.present || !s.id.present {
                return None;
            }
            r.row.steps.push(s);
            Some(())
        })?;
        Some(span(start, self.row.steps.len()))
    }

    fn feed(&mut self) -> Option<Live> {
        let mut f = Live::default();
        self.object(|r, k| {
            match k {
                "source" => f.source = r.string()?,
                "host" => f.host = r.string()?,
                "query" => f.query = r.string()?,
                "show" => f.show = r.strings()?,
                "hidden" => f.hidden = r.strings()?,
                "days" => {
                    f.days = r.integer()?;
                    f.has_days = true;
                }
                _ => return None,
            }
            Some(())
        })?;
        (f.source.present && f.host.present && f.show.present && f.hidden.present).then_some(f)
    }

    fn said(&mut self) -> Option<Said> {
        let mut s = Said::default();
        let mut loud = None;
        let mut gone = None;
        self.object(|r, k| {
            match k {
                "text" => s.text = r.string()?,
                "loud" => loud = Some(r.flag()? == 2),
                "gone" => gone = Some(r.flag()? == 2),
                _ => return None,
            }
            Some(())
        })?;
        s.loud = loud?;
        s.gone = gone?;
        s.text.present.then_some(s)
    }

    fn mark(&mut self) -> Option<Mark> {
        let mut m = Mark::default();
        self.object(|r, k| {
            match k {
                "key" => m.key = r.string()?,
                "words" => m.words = r.string()?,
                "seen" => m.seen = r.string()?,
                "folder" => m.folder = r.string()?,
                "said" => m.said = r.said()?,
                "heard" => m.heard = r.said()?,
                "yours" => m.yours = r.flag()?,
                "moved" => m.moved = r.flag()?,
                "news" => m.news = r.flag()?,
                "came" => {
                    m.came = r.double()?;
                    m.has_came = true;
                }
                _ => return None,
            }
            Some(())
        })?;
        m.key.present.then_some(m)
    }

    fn entry(&mut self) -> Option<()> {
        let mut t = Entry::default();
        let mut detail = None;
        self.object(|r, k| {
            match k {
                "url" => t.url = r.string()?,
                "title" => t.title = r.string()?,
                "pin" => t.pin = r.string()?,
                "id" => t.id = r.string()?,
                "name" => t.name = r.string()?,
                "home" => t.home = r.string()?,
                "homeTitle" => t.home_title = r.string()?,
                "engine" => t.engine = r.string()?,
                "kept" => t.kept = r.flag()?,
                "shared" => t.shared = r.flag()?,
                "seen" => {
                    t.seen = r.double()?;
                    t.has_seen = true;
                }
                "depth" => {
                    t.depth = r.double()?;
                    t.has_depth = true;
                }
                "visits" => {
                    t.visits = r.integer()?;
                    t.has_visits = true;
                }
                _ => {
                    let d = detail.get_or_insert_with(Detail::default);
                    match k {
                        "folder" => d.folder = r.string()?,
                        "folderName" => d.name = r.string()?,
                        "folderMark" => d.mark = r.string()?,
                        "folderColor" => d.color = r.string()?,
                        "folderSearch" => d.search = r.string()?,
                        "folderToday" => d.today = r.flag()?,
                        "folderOrdinaryToday" => d.ordinary = r.flag()?,
                        "folderOpen" => d.open = r.flag()?,
                        "folderLinked" => d.linked = r.flag()?,
                        "customMark" => d.custom_mark = r.string()?,
                        "folderPath" => d.path = r.path()?,
                        "folderLive" => d.feed = r.feed()?,
                        "live" => d.live = r.mark()?,
                        _ => return None,
                    }
                }
            }
            Some(())
        })?;
        if !t.url.present || !t.title.present {
            return None;
        }
        if let Some(d) = detail {
            self.row.details.push(d);
            t.detail = self.row.details.len();
        }
        self.row.tabs.push(t);
        Some(())
    }

    fn pair(&mut self) -> Option<()> {
        let (mut first, mut second, mut share) = (None, None, None);
        self.object(|r, k| {
            match k {
                "first" => first = Some(r.integer()?),
                "second" => second = Some(r.integer()?),
                "share" => share = Some(r.double()?),
                _ => return None,
            }
            Some(())
        })?;
        self.row.pairs.push(Split {
            first: first?,
            second: second?,
            share: share?,
        });
        Some(())
    }
}

fn parse(input: &[u8]) -> Option<Decoded> {
    std::str::from_utf8(input).ok()?;
    let mut reader = Reader {
        input,
        row: Decoded::default(),
    };
    let (mut active, mut tabs) = (false, false);
    reader.space();
    reader.object(|r, k| {
        match k {
            "active" => {
                r.row.active = r.integer()?;
                active = true;
            }
            "nothingInFront" => r.row.nothing = r.flag()?,
            "pairs" => {
                r.array(Reader::pair)?;
                r.row.has_pairs = true;
            }
            "tabs" => {
                r.array(Reader::entry)?;
                tabs = true;
            }
            _ => return None,
        }
        Some(())
    })?;
    reader.space();
    (reader.input.is_empty() && active && tabs).then_some(reader.row)
}

/// # Safety
/// Lend size input bytes and a writable view for this call. The returned
/// owner keeps every field of the view alive until phantom_decoded_free.
#[no_mangle]
pub unsafe extern "C" fn phantom_decode(
    input: *const u8,
    size: usize,
    view: &mut Session,
) -> *mut Decoded {
    let Some(row) = parse(unsafe { read(input, size) }) else {
        *view = Session::default();
        return std::ptr::null_mut();
    };
    *view = row.view();
    Box::into_raw(Box::new(row))
}

/// # Safety
/// Release an owner from phantom_decode exactly once, after its last use.
#[no_mangle]
pub unsafe extern "C" fn phantom_decoded_free(owner: *mut Decoded) {
    if !owner.is_null() {
        drop(unsafe { Box::from_raw(owner) });
    }
}

#[cfg(test)]
mod tests {
    use super::super::{phantom_bytes_free, phantom_encode};
    use super::*;

    const ROW: &[u8] = br#"{
        "tabs":[{"url":"https:\/\/example.test","title":"\uD83D\uDE80\u0000\t\/\\\b\f\r\n\"",
          "seen":1.5e+2,"visits":42,"engine":"future","folderOpen":false,"folderPath":[
          {"name":"work","id":"parent","open":true,"color":"green"}],
          "folderLive":{"source":"foo","host":"test","show":["","one"],"hidden":[],"days":-1},
          "live":{"key":"item","came":-0.25,"said":{"text":"ok","loud":true,"gone":false}}}],
        "active":-2,"pairs":[{"second":0,"first":1,"share":5e-1}],"nothingInFront":false}"#;

    #[test]
    fn owner_survives_the_input_and_two_round_trips() {
        let mut view = Session::default();
        let owner = {
            let data = ROW.to_vec();
            unsafe { phantom_decode(data.as_ptr(), data.len(), &mut view) }
        };
        assert!(!owner.is_null());
        let bytes = unsafe { phantom_encode(&view) };
        unsafe { phantom_decoded_free(owner) };
        assert!(!bytes.data.is_null());
        let row = parse(unsafe { read(bytes.data, bytes.len) }).unwrap();
        unsafe { phantom_bytes_free(bytes) };
        assert_eq!((row.active, row.nothing), (-2, 1));
        assert_eq!(row.pairs[0].share, 0.5);
        let t = &row.tabs[0];
        assert_eq!(t.url.get(&row.bytes).unwrap(), b"https://example.test");
        assert_eq!(
            t.title.get(&row.bytes).unwrap(),
            "🚀\0\t/\\\x08\x0c\r\n\"".as_bytes()
        );
        assert_eq!((t.seen, t.visits), (150., 42));
        let d = &row.details[t.detail - 1];
        assert_eq!(d.open, 1);
        assert_eq!(d.path.get(&row.steps).unwrap()[0].open, 2);
        assert_eq!(d.feed.show.get(&row.items).unwrap().len(), 2);
        assert_eq!(d.feed.hidden.get(&row.items).unwrap().len(), 0);
        assert!(d.live.said.loud);
        assert_eq!(d.live.came, -0.25);
    }

    #[test]
    fn no_valid_prefix_leaks_a_partial_row() {
        for i in 0..ROW.len() {
            let mut out = Session {
                count: 100,
                ..Session::default()
            };
            assert!(unsafe { phantom_decode(ROW.as_ptr(), i, &mut out) }.is_null());
            assert_eq!(out.count, 0);
            assert!(out.tabs.is_null());
        }
        let mut invalid = ROW.to_vec();
        invalid.push(b'x');
        assert!(parse(&invalid).is_none());
        invalid[0] = 0xff;
        assert!(parse(&invalid).is_none());
    }

    #[test]
    fn unsupported_or_malformed_fields_use_the_compatibility_reader() {
        for field in [
            r#""url":"other""#,
            r#""title":null"#,
            r#""pin":false"#,
            r#""seen":1e+"#,
            r#""depth":01.1"#,
            r#""seen":1e400"#,
            r#""seen":-10e-500"#,
            r#""visits":9223372036854775808"#,
            r#""visits":1.2"#,
            r#""seen":.5"#,
            r#""seen":NaN"#,
            r#""engine":"\udaaa""#,
            r#""id":"\udfff""#,
            r#""id":"\ud800\u0041""#,
            r#""name":"\x12""#,
            r#""name":"\u123""#,
            r#""folderLive":{"source":"a","host":"b","show":[]}"#,
            r#""live":{"key":"key","said":{"text":"ok","gone":true}}"#,
            r#""folderPath":[{"name":"no id"}]"#,
            r#""future":{"kept":true}"#,
            r#""shared":true,"shared":false"#,
            r#""name":"oops","#,
        ] {
            let input =
                format!(r#"{{"active":0,"tabs":[{{"title":"title","url":"url",{field}}}]}}"#);
            assert!(parse(input.as_bytes()).is_none(), "{field}");
        }
        for malformed in [
            r#"{"tabs":[]}"#,
            r#"{"active":1,"tabs":[{"url":"a"}]}"#,
            r#"{"active":1,"tabs":[{"title":"a"}]}"#,
            r#"{"active":0,"tabs":[],"pairs":[{"first":0,"second":2}]}"#,
            r#"{"active":1,"tabs":[],"active":2}"#,
            r#"{"active":0,"tabs":[],}"#,
        ] {
            assert!(parse(malformed.as_bytes()).is_none(), "{malformed}");
        }
    }

    #[test]
    fn byte_mutations_always_reject_or_round_trip() {
        let mut changed = ROW.to_vec();
        for (i, old) in ROW.iter().enumerate() {
            for byte in [0, b'\\', b'"', b'}', b'-', b'9', b' ', 0xff] {
                changed[i] = byte;
                if let Some(row) = parse(&changed) {
                    let out = unsafe { phantom_encode(&row.view()) };
                    assert!(!out.data.is_null());
                    assert!(parse(unsafe { read(out.data, out.len) }).is_some());
                    unsafe { phantom_bytes_free(out) };
                }
            }
            changed[i] = *old;
        }
    }
}
