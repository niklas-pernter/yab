//! Compile subscription text in one call. The host supplies source trust and
//! recognizes navigation skips. No network or file operations occur here.
mod cosmetic;
mod network;
mod render;

use super::{read, storage::Text};
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;

#[derive(Clone, Hash, PartialEq, Eq)]
enum Action {
    Block,
    Allow,
    Hide(Rc<str>),
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct Rule {
    action: Action,
    filter: Rc<str>,
    case_sensitive: bool,
    types: u16,
    party: Option<&'static str>,
    context: Option<&'static str>,
    domains: Vec<String>,
    unless: bool,
}

impl Rule {
    fn new(action: Action, filter: Rc<str>) -> Self {
        Self {
            action,
            filter,
            case_sensitive: false,
            types: 0,
            party: None,
            context: None,
            domains: vec![],
            unless: false,
        }
    }
}

#[derive(Default)]
struct Group {
    seen: HashSet<Rc<Rule>>,
    order: Vec<Rc<Rule>>,
}

impl Group {
    fn insert(&mut self, rule: Rule) {
        let rule = Rc::new(rule);
        if self.seen.insert(rule.clone()) {
            self.order.push(rule);
        }
    }
}

#[derive(Default)]
struct Rules {
    blocks: Group,
    exceptions: Group,
    important: Group,
    unhide: Group,
    generic: Vec<Rc<Rule>>,
    unhidden: HashSet<String>,
    sites: BTreeSet<String>,
    skips: String,
    skipped: usize,
}

impl Rules {
    fn insert(&mut self, rule: Rule, important: bool) {
        let group = if rule.action == Action::Allow {
            &mut self.exceptions
        } else if important {
            &mut self.important
        } else {
            &mut self.blocks
        };
        group.insert(rule);
    }

    fn count(&self) -> usize {
        self.blocks.order.len()
            + self.exceptions.order.len()
            + self.important.order.len()
            + self.generic.len()
            + self.unhide.order.len()
    }
}

#[repr(C)]
pub struct Source {
    end: usize,
    trusted: bool,
}

fn unbadfilter(line: &str) -> Option<String> {
    let (head, tail) = line.rsplit_once('$')?;
    let mut out = head.to_owned();
    let mut separator = '$';
    for option in tail
        .split(',')
        .filter(|s| !s.is_empty() && *s != "badfilter")
    {
        out.push(separator);
        out.push_str(option);
        separator = ',';
    }
    Some(out)
}

fn parse(data: &[u8], sources: &[Source], is_skip: impl Fn(&str) -> bool) -> Option<Rules> {
    let mut start = 0;
    let mut canceled = HashSet::new();
    let mut lines = Vec::new();
    for source in sources {
        let text = std::str::from_utf8(data.get(start..source.end)?).ok()?;
        start = source.end;
        for line in text.split('\n') {
            let line = line.trim_matches([' ', '\t', '\r']);
            if line.is_empty() || line.starts_with(['!', '[']) {
                continue;
            }
            let bad = line.contains("badfilter");
            // Swift has Unicode normalization and grapheme semantics. Fall
            // back for such inputs unless the selector is certainly invalid
            // (non-ASCII inside an ASCII-delimited CSS selector).
            if !line.is_ascii() {
                let (sites, _, selector) = cosmetic::marker(line)?;
                let body = selector.trim_matches([' ', '\t']);
                if bad
                    || line.contains("urlskip=")
                    || !sites.is_ascii()
                    || !body.as_bytes().first().is_some_and(u8::is_ascii)
                    || !body.as_bytes().last().is_some_and(u8::is_ascii)
                {
                    return None;
                }
            }
            if bad {
                if let Some(undone) = unbadfilter(line) {
                    canceled.insert(undone);
                }
            }
            lines.push((line, bad, source.trusted));
        }
    }
    if start != data.len() {
        return None;
    }

    let mut rules = Rules::default();
    let mut hides = cosmetic::Hides::default();
    for (line, bad, trusted) in lines {
        if bad || canceled.contains(line) {
            rules.skipped += 1;
            continue;
        }
        if line.contains("urlskip=") && is_skip(line) {
            if trusted {
                rules.skips.push_str(line);
                rules.skips.push('\n');
            }
            rules.skipped += 1;
            continue;
        }
        if let Some(host) = network::hosts_line(line) {
            if canceled.contains(&format!("||{}^", host.to_ascii_lowercase())) {
                rules.skipped += 1;
            } else {
                network::host_rules(host, &mut rules);
            }
            continue;
        }
        if line.starts_with('#')
            && !["##", "#@#", "#?#", "#$#"]
                .iter()
                .any(|m| line.starts_with(m))
        {
            continue;
        }
        let accepted = match cosmetic::marker(line) {
            Some((sites, marker, selector)) => hides.take(sites, marker, selector),
            None => network::take(line, &mut rules),
        };
        if accepted.is_none() {
            rules.skipped += 1;
        }
    }
    // Release the de-duplication tables before allocating WebKit's JSON.
    for group in [
        &mut rules.blocks,
        &mut rules.exceptions,
        &mut rules.important,
        &mut rules.unhide,
    ] {
        group.seen = HashSet::new();
    }
    hides.finish(&mut rules);
    Some(rules)
}

#[derive(Default)]
pub struct Compiled {
    data: String,
    lists: Vec<Text>,
}

#[repr(C)]
#[derive(Default)]
pub struct View {
    data: *const u8,
    size: usize,
    lists: *const Text,
    count: usize,
    sites: Text,
    skips: Text,
    rules: usize,
    exceptions: usize,
    skipped: usize,
    left: usize,
    hiding: usize,
    valid: bool,
}

fn compile(rules: Rules, per_list: usize, cap: usize) -> (Box<Compiled>, View) {
    let mut owner = Box::<Compiled>::default();
    let mut view = View {
        rules: rules.count(),
        exceptions: rules.exceptions.order.len(),
        skipped: rules.skipped,
        ..View::default()
    };
    if let Some((left, hiding)) = owner.render(&rules, per_list, cap) {
        view.valid = true;
        view.left = left;
        view.hiding = hiding;
    } else {
        owner.lists.clear();
        owner.data.clear();
    }
    let start = owner.data.len();
    for site in rules.sites {
        if start != owner.data.len() {
            owner.data.push('\n');
        }
        owner.data.push_str(&site);
    }
    view.sites = Text::span(start, owner.data.len());
    let start = owner.data.len();
    owner.data.push_str(&rules.skips);
    view.skips = Text::span(start, owner.data.len());
    view.data = owner.data.as_ptr();
    view.size = owner.data.len();
    view.lists = owner.lists.as_ptr();
    view.count = owner.lists.len();
    (owner, view)
}

/// # Safety
/// Lend size bytes and count source descriptors, a synchronous predicate
/// and one disjoint writable view. Release the owner after copying the view.
#[no_mangle]
pub unsafe extern "C" fn phantom_compile_filters(
    data: *const u8,
    size: usize,
    sources: *const Source,
    count: usize,
    per_list: usize,
    cap: usize,
    is_skip: extern "C" fn(*const u8, usize) -> bool,
    out: *mut View,
) -> *mut Compiled {
    if per_list == 0 || out.is_null() {
        return std::ptr::null_mut();
    }
    let data = unsafe { read(data, size) };
    let sources = unsafe { read(sources, count) };
    let Some(rules) = parse(data, sources, |line| is_skip(line.as_ptr(), line.len())) else {
        return std::ptr::null_mut();
    };
    let (owner, view) = compile(rules, per_list, cap);
    unsafe { out.write(view) };
    Box::into_raw(owner)
}

/// # Safety
/// Release a live compiler result exactly once. All its spans expire here.
#[no_mangle]
pub unsafe extern "C" fn phantom_filters_free(owner: *mut Compiled) {
    if !owner.is_null() {
        drop(unsafe { Box::from_raw(owner) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(end: usize) -> Source {
        Source {
            end,
            trusted: false,
        }
    }

    fn rules(s: &str) -> Rules {
        parse(s.as_bytes(), &[source(s.len())], |_| false).unwrap()
    }

    #[test]
    fn rejects_bad_offsets_and_ambiguous_unicode() {
        assert!(parse(b"abc", &[source(4)], |_| false).is_none());
        assert!(parse(b"abc", &[source(3), source(2)], |_| false).is_none());
        assert!(parse(b"abc", &[source(2)], |_| false).is_none());
        assert!(parse("é".as_bytes(), &[source(1), source(2)], |_| false).is_none());
        let text = "||ads.test^$reason=café";
        assert!(parse(text.as_bytes(), &[source(text.len())], |_| false).is_none());
        assert_eq!(rules("! héllo\n##.ad:has-text(広告)").skipped, 1);
    }

    #[test]
    fn keeps_trust_on_its_own_side_of_a_boundary() {
        let first = "abc$urlskip=?a";
        let last = "def$urlskip=?b";
        let input = format!("{first}{last}");
        let sources = [
            source(first.len()),
            Source {
                end: input.len(),
                trusted: true,
            },
        ];
        let made = parse(input.as_bytes(), &sources, |_| true).unwrap();
        assert_eq!(made.skips, format!("{last}\n"));
        assert_eq!((made.count(), made.skipped), (0, 2));
    }

    #[test]
    fn document_rules_require_an_explicit_scope() {
        let made = rules("*\n|http\n|https://\n://\n*$domain=~bad.test\n||ad.test^");
        assert_eq!(made.skipped, 5);
        assert_eq!(made.blocks.order.len(), 2);
        assert_eq!(made.blocks.order[0].types & 1, 0);
        assert_eq!(made.blocks.order[1].context, Some("child-frame"));
        let canceled = rules("0.0.0.0 Ad.test\n||ad.test^\n||ad.test^$badfilter");
        assert_eq!((canceled.count(), canceled.skipped), (0, 3));
    }

    #[test]
    fn site_exceptions_apply_before_deduplication() {
        let made = rules("a.test,shop.b.test,c.test##.box\n@@||a.test^$ghide\n@@||a.test^$ehide\nb.test#@#.box\nads.c.test#@#.box");
        assert_eq!(made.count(), 1);
        assert_eq!(made.unhide.order.len(), 1);
        assert_eq!(made.skipped, 1);
        assert!(made.sites.is_empty());
    }

    #[test]
    fn keeps_the_important_tail_even_without_a_body() {
        let (owner, view) = compile(rules("ads$image,important\n@@ads$image"), 8, 8);
        assert!(view.valid);
        assert_eq!((view.count, view.rules), (1, 2));
        assert_eq!(
            owner.data,
            r#"[{"trigger":{"url-filter":"ads","resource-type":["image","svg-document"]},"action":{"type":"ignore-previous-rules"}},{"trigger":{"url-filter":"ads","resource-type":["image","svg-document"]},"action":{"type":"block"}}]"#
        );
        let (_, view) = compile(rules("ads$image\n@@ads$image\n@@abc$image"), 4, 8);
        assert!(!view.valid);
        assert_eq!((view.count, view.exceptions), (0, 2));
    }

    #[test]
    fn reserves_tail_space_at_the_webkit_action_limit() {
        let mut made = rules("ads$domain=a.test,script\n@@ok.test$script");
        let conditional = made.blocks.order[0].clone();
        made.blocks.order.resize(65534, conditional);
        let (owner, view) = compile(made, 149000, 149000);
        assert!(view.valid);
        assert_eq!((view.count, view.left), (2, 0));
        assert_eq!(owner.data.matches("ignore-previous-rules").count(), 2);
    }
}
