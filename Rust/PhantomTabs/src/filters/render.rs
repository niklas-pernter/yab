//! Select the same prefix of source-ordered rules for each budget. WebKit
//! applies exceptions only within a list, so every part repeats its tail.
use super::{network::TYPES, Action, Compiled, Rule, Rules, Text};
use crate::runtime::{partition, Action as Cost};
use std::fmt::Write;
use std::rc::Rc;

const MAX_ACTIONS: usize = u16::MAX as usize - 1;

fn quote(out: &mut String, value: &str) {
    out.push('"');
    let mut start = 0;
    for (i, byte) in value.bytes().enumerate() {
        if byte >= 32 && byte != b'\\' && byte != b'"' {
            continue;
        }
        out.push_str(&value[start..i]);
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\t' => out.push_str("\\t"),
            b'\r' => out.push_str("\\r"),
            b'\n' => out.push_str("\\n"),
            _ => {
                let _ = write!(out, "\\u{byte:04x}");
            }
        }
        start = i + 1;
    }
    out.push_str(&value[start..]);
    out.push('"');
}

impl Rule {
    fn json(&self, out: &mut String) {
        out.push_str(r#"{"trigger":{"url-filter":"#);
        quote(out, &self.filter);
        if self.case_sensitive {
            out.push_str(r#","url-filter-is-case-sensitive":true"#);
        }
        if self.types != 0 {
            out.push_str(r#","resource-type":["#);
            let mut flags = self.types;
            while flags != 0 {
                let bit = flags.trailing_zeros() as usize;
                out.push('"');
                out.push_str(TYPES[bit]);
                out.push('"');
                flags &= flags - 1;
                if flags != 0 {
                    out.push(',');
                }
            }
            out.push(']');
        }
        if let Some(party) = self.party {
            out.push_str(r#","load-type":["#);
            quote(out, party);
            out.push(']');
        }
        if let Some(context) = self.context {
            out.push_str(r#","load-context":["#);
            quote(out, context);
            out.push(']');
        }
        if !self.domains.is_empty() {
            out.push_str(if self.unless {
                r#","unless-domain":["#
            } else {
                r#","if-domain":["#
            });
            for (i, domain) in self.domains.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                // domain() has restricted these to ASCII host bytes.
                out.push_str("\"*");
                out.push_str(domain);
                out.push('"');
            }
            out.push(']');
        }
        out.push_str(r#"},"action":{"type":"#);
        match &self.action {
            Action::Allow => out.push_str("\"ignore-previous-rules\""),
            Action::Block => out.push_str("\"block\""),
            Action::Hide(selector) => {
                out.push_str(r#""css-display-none","selector":"#);
                quote(out, selector);
            }
        }
        out.push_str("}}");
    }

    fn cost(&self) -> Cost {
        if self.action == Action::Allow {
            return Cost { kind: 2, key: 0 };
        }
        if !self.domains.is_empty() {
            return Cost { kind: 1, key: 0 };
        }
        if matches!(self.action, Action::Hide(_)) {
            // Only generic hides can reach the universal root. They share
            // the same .* trigger and occupy a separate list from blocks.
            return Cost {
                kind: if &*self.filter == ".*" { 3 } else { 0 },
                key: 0,
            };
        }
        let party = match self.party {
            Some("first-party") => 1,
            Some(_) => 2,
            None => 0,
        };
        let frame = match self.context {
            Some("top-frame") => 1,
            Some(_) => 2,
            None => 0,
        };
        let flags =
            (self.types as usize) << 5 | party << 3 | frame << 1 | usize::from(self.case_sensitive);
        Cost {
            kind: 3,
            key: flags,
        }
    }
}

impl Compiled {
    fn share(&mut self, body: &[Rc<Rule>], room: usize, tail: &[Rc<Rule>]) -> Option<()> {
        let costs: Vec<_> = body.iter().map(|r| r.cost()).collect();
        let mut ends = vec![0; body.len()];
        let count = partition(&costs, room, tail.len(), MAX_ACTIONS, &mut ends)?;
        ends.truncate(count);
        if body.is_empty() && !tail.is_empty() {
            ends.push(0);
        }
        let mut start = 0;
        for end in ends {
            let offset = self.data.len();
            self.data.push('[');
            for (i, rule) in body[start..end].iter().chain(tail).enumerate() {
                if i > 0 {
                    self.data.push(',');
                }
                rule.json(&mut self.data);
            }
            self.data.push(']');
            self.lists.push(Text::span(offset, self.data.len()));
            start = end;
        }
        Some(())
    }

    pub(super) fn render(
        &mut self,
        rules: &Rules,
        per_list: usize,
        cap: usize,
    ) -> Option<(usize, usize)> {
        let most = (cap / per_list).max(1);
        let limit = per_list / 4;
        let exceptions = &rules.exceptions.order;
        let important = &rules.important.order;
        let unhide = &rules.unhide.order;
        let keep = limit.checked_sub(exceptions.len())?.min(important.len());
        let mut tail = exceptions.clone();
        tail.extend_from_slice(&important[..keep]);
        let mut hiding_tail: Vec<_> = exceptions
            .iter()
            .filter(|r| r.types == 0)
            .cloned()
            .collect();
        let unhide_count = (limit - hiding_tail.len()).min(unhide.len());
        hiding_tail.extend_from_slice(&unhide[..unhide_count]);
        let mut left = important.len() - keep + unhide.len() - unhide_count;

        let room = per_list - tail.len();
        let blocks = &rules.blocks.order;
        let needed = blocks.len().div_ceil(room).max(usize::from(keep > 0));
        let selected = blocks.len().min(most.saturating_mul(room));
        left += blocks.len() - selected;
        let hiding_room = per_list - hiding_tail.len();
        let generic = &rules.generic;
        let hiding_count = generic
            .len()
            .min(most.saturating_sub(needed).saturating_mul(hiding_room));
        left += generic.len() - hiding_count;

        self.data
            .reserve((selected + hiding_count).min(300_000) * 192);
        if needed > 0 {
            self.share(&blocks[..selected], room, &tail)?;
        }
        let blocking = self.lists.len();
        if hiding_count > 0 {
            self.share(&generic[..hiding_count], hiding_room, &hiding_tail)?;
        }
        Some((left, self.lists.len() - blocking))
    }
}
