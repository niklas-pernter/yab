//! Network filters and hosts lines. A pattern may become both a request
//! rule and a frame rule. The top document is covered only when specified.
use super::{Action, Rule, Rules};
use std::rc::Rc;

// Bit positions follow WebKit's resource names in sorted output order.
pub(super) const TYPES: [&str; 12] = [
    "document",
    "fetch",
    "font",
    "image",
    "media",
    "other",
    "ping",
    "popup",
    "script",
    "style-sheet",
    "svg-document",
    "websocket",
];
const DOCUMENT: u16 = 1;
const POPUP: u16 = 1 << 7;
const LOADS: u16 = ((1 << TYPES.len()) - 1) & !DOCUMENT;
const EVERYTHING: u16 = LOADS & !POPUP;
fn kind(name: &str) -> Option<u16> {
    Some(match name {
        "xhr" | "xmlhttprequest" => 1 << 1,
        "font" => 1 << 2,
        "image" => (1 << 3) | (1 << 10),
        "media" => 1 << 4,
        "other" | "object" => 1 << 5,
        "ping" | "beacon" => 1 << 6,
        "script" => 1 << 8,
        "stylesheet" | "css" => 1 << 9,
        "websocket" => 1 << 11,
        _ => return None,
    })
}

fn host_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_')
}

pub(super) fn domain(s: &str) -> Option<String> {
    (s.contains('.') && !s.starts_with('.') && !s.ends_with('.') && s.bytes().all(host_byte))
        .then(|| s.to_ascii_lowercase())
}

fn pure_host(pattern: &str) -> Option<String> {
    domain(pattern.strip_prefix("||")?.strip_suffix('^')?)
}

pub(super) fn hosts_line(line: &str) -> Option<&str> {
    if !line.starts_with(['0', '1', ':']) {
        return None;
    }
    let mut parts = line.split([' ', '\t']).filter(|s| !s.is_empty());
    match parts.next()? {
        "127.0.0.1" | "0.0.0.0" | "::1" | "::" => parts.next(),
        _ => None,
    }
}

const PREFIX: &str = r"^[a-z-]+://([^/]*\.)?";
pub(super) fn on_site(host: &str) -> Rc<str> {
    format!("{PREFIX}{}[/:]", host.replace('.', r"\.")).into()
}

pub(super) fn host_rules(host: &str, rules: &mut Rules) {
    if let Some(site) = domain(host).filter(|s| s != "localhost.localdomain") {
        of_loads(Rule::new(Action::Block, on_site(&site)), false, rules);
    }
}

fn everywhere(pattern: &str) -> bool {
    let lower = pattern.to_ascii_lowercase();
    let anchored = lower.starts_with('|') && !lower.starts_with("||");
    let rest = lower[usize::from(anchored)..].trim_end_matches(['*', '^']);
    rest.is_empty()
        || ["https://", "http://", "wss://", "ws://"].iter().any(|s| {
            if anchored {
                s.starts_with(rest)
            } else {
                s.contains(rest)
            }
        })
}

// Input has already passed the ASCII check. Only emit the regex subset
// accepted by WKContentRuleListStore.
fn url_filter(mut pattern: &str) -> Option<Rc<str>> {
    if pattern.contains(' ') {
        return None;
    }
    let mut out = String::with_capacity(pattern.len().saturating_mul(2).min(1024) + 24);
    if let Some(rest) = pattern.strip_prefix("||") {
        let (host, suffix) = rest.split_at(
            rest.find(['/', '^', '?', '*', '|', ':'])
                .unwrap_or(rest.len()),
        );
        if !host.contains('.') || !host.bytes().all(host_byte) {
            return None;
        }
        out.push_str(PREFIX);
        out.push_str(&host.to_ascii_lowercase().replace('.', r"\."));
        pattern = suffix;
        if let Some(rest) = pattern.strip_prefix('^') {
            out.push_str("[/:]");
            pattern = rest;
        }
    } else if let Some(rest) = pattern.strip_prefix('|') {
        out.push('^');
        pattern = rest;
    }
    let mut end = pattern.ends_with('|');
    pattern = if end {
        &pattern[..pattern.len() - 1]
    } else {
        pattern.trim_end_matches('*')
    };
    if out.is_empty() {
        pattern = pattern.trim_start_matches('*');
        if pattern.len() < 3 {
            return None;
        }
    }
    for (i, b) in pattern.bytes().enumerate() {
        match b {
            b'*' => out.push_str(".*"),
            b'^' if i + 1 == pattern.len() => {
                out.push_str(if end {
                    "[^a-zA-Z0-9_.%-]?"
                } else {
                    "([^a-zA-Z0-9_.%-].*)?"
                });
                end = true;
            }
            b'^' => out.push_str("[^a-zA-Z0-9_.%-]"),
            _ => {
                if br".?+()[]{}$|\".contains(&b) {
                    out.push('\\');
                }
                out.push(b as char);
            }
        }
        if out.len() > 1024 {
            return None;
        }
    }
    if end {
        out.push('$');
    }
    (out.len() <= 1024).then(|| out.into())
}

fn of_loads(mut rule: Rule, important: bool, rules: &mut Rules) {
    rule.types = LOADS;
    rules.insert(rule.clone(), important);
    rule.types = DOCUMENT;
    rule.context = Some("child-frame");
    rules.insert(rule, important);
}

#[derive(Default)]
struct Options {
    count: usize,
    important: bool,
    whole: bool,
    wanted: u16,
    unwanted: u16,
    frames: Option<&'static str>,
    document_only: bool,
    webrtc: bool,
    hiding: bool,
    unhide_all: bool,
    non_hiding: bool,
    odd_domain: bool,
}

impl Options {
    fn parse(&mut self, raw: &str, rule: &mut Rule, exception: bool) -> Option<()> {
        for token in raw.split(',') {
            self.count += 1;
            let (key, value) = token
                .split_once('=')
                .map_or((token, None), |(k, v)| (k, Some(v)));
            let key = key.to_ascii_lowercase();
            match key.as_str() {
                "domain" | "from" => {
                    for piece in value?.split('|').filter(|p| !p.is_empty()) {
                        if let Some(excluded) = piece.strip_prefix('~') {
                            if !rule.unless && !rule.domains.is_empty() {
                                return None;
                            }
                            rule.unless = true;
                            rule.domains.push(domain(excluded)?);
                        } else if let Some(site) = domain(piece) {
                            if rule.unless {
                                return None;
                            }
                            rule.domains.push(site);
                        } else {
                            self.odd_domain = true;
                        }
                    }
                    continue;
                }
                "generichide" | "ghide" | "elemhide" | "ehide" if exception => {
                    self.hiding = true;
                    self.unhide_all |= matches!(key.as_str(), "elemhide" | "ehide");
                    continue;
                }
                "third-party" | "3p" | "~first-party" | "~1p"
                    if rule.party != Some("first-party") =>
                {
                    rule.party = Some("third-party")
                }
                "first-party" | "1p" | "~third-party" | "~3p"
                    if rule.party != Some("third-party") =>
                {
                    rule.party = Some("first-party")
                }
                "match-case" => rule.case_sensitive = true,
                "important" => self.important = true,
                "all" => self.whole = true,
                "reason" | "~webrtc" => (),
                "doc" | "document" if exception => self.document_only = true,
                "doc" | "document" => {
                    self.frames = Some(if self.frames == Some("child-frame") {
                        "any"
                    } else {
                        "top-frame"
                    })
                }
                "frame" | "subdocument" => {
                    self.frames = Some(if self.frames == Some("top-frame") {
                        "any"
                    } else {
                        "child-frame"
                    })
                }
                "popup" => self.wanted |= POPUP,
                "webrtc" => self.webrtc = true,
                name => {
                    if let Some(excluded) = name.strip_prefix('~') {
                        self.unwanted |= kind(excluded)?;
                    } else {
                        self.wanted |= kind(name)?;
                    }
                }
            }
            self.non_hiding = true;
        }
        rule.domains.sort_unstable();
        rule.domains.dedup();
        if (self.webrtc && self.wanted == 0 && self.frames.is_none())
            || (self.wanted != 0 && self.unwanted != 0)
        {
            return None;
        }
        Some(())
    }
}

fn unhide(pattern: &str, mut rule: Rule, opts: &Options, rules: &mut Rules) -> Option<()> {
    if opts.non_hiding || rule.unless {
        return None;
    }
    if let Some(host) = pure_host(pattern).filter(|_| rule.domains.is_empty()) {
        rule.domains.push(host);
        rule.filter = ".*".into();
    } else if pattern.is_empty() || pattern == "*" {
        if rule.domains.is_empty() {
            return None;
        }
        rule.filter = ".*".into();
    } else {
        if everywhere(pattern) && rule.domains.is_empty() {
            return None;
        }
        rule.filter = url_filter(pattern)?;
    }
    if opts.unhide_all {
        if rule.domains.is_empty() || &*rule.filter != ".*" {
            return None;
        }
        rules.unhidden.extend(rule.domains.iter().cloned());
    }
    rules.unhide.insert(rule);
    Some(())
}

pub(super) fn take(line: &str, rules: &mut Rules) -> Option<()> {
    let exception = line.starts_with("@@");
    let mut pattern = line.strip_prefix("@@").unwrap_or(line);
    if pattern.starts_with('/')
        && pattern.len() > 2
        && (pattern.ends_with('/') || pattern.contains("/$"))
    {
        return None;
    }
    let mut rule = Rule::new(
        if exception {
            Action::Allow
        } else {
            Action::Block
        },
        "".into(),
    );
    let mut opts = Options::default();
    if let Some((head, raw)) = pattern.rsplit_once('$') {
        if raw
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'~')
        {
            opts.parse(raw, &mut rule, exception)?;
            pattern = head;
        }
    }
    if opts.hiding {
        return unhide(pattern, rule, &opts, rules);
    }
    if opts.odd_domain {
        return None;
    }
    if opts.document_only {
        if opts.count != 1 || !rule.domains.is_empty() {
            return None;
        }
        rule.domains.push(pure_host(pattern)?);
        rule.filter = ".*".into();
        rules.insert(rule, false);
        return Some(());
    }
    // Never widen a scheme or a universal pattern to the whole web.
    if pattern.is_empty() || pattern == "*" || everywhere(pattern) {
        if rule.domains.is_empty() || rule.unless {
            return None;
        }
        rule.filter = url_filter(pattern).unwrap_or_else(|| ".*".into());
    } else {
        rule.filter = url_filter(pattern)?;
    }
    if opts.unwanted != 0 {
        opts.wanted = EVERYTHING & !opts.unwanted;
    }
    if opts.whole {
        opts.wanted = 0;
        opts.frames = None;
    }
    if opts.wanted != 0 {
        rule.types = opts.wanted;
        rules.insert(rule.clone(), opts.important);
    }
    if let Some(frame) = opts.frames {
        rule.types = DOCUMENT;
        if frame != "any" {
            rule.context = Some(frame);
        }
        rules.insert(rule, opts.important);
    } else if opts.wanted == 0 {
        if opts.whole
            || (!exception && rule.party == Some("third-party") && pure_host(pattern).is_some())
        {
            rules.insert(rule, opts.important);
        } else {
            of_loads(rule, opts.important, rules);
        }
    }
    Some(())
}
