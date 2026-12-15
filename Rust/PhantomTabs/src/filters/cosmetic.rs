//! Gather selectors across every source before resolving site exceptions.
use super::network::{domain, on_site};
use super::{Action, Rule, Rules};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

pub(super) fn marker(line: &str) -> Option<(&str, &str, &str)> {
    let hash = line.find('#')?;
    let (sites, body) = line.split_at(hash);
    if sites.contains('[') {
        return None;
    }
    for marker in ["##", "#@#", "#?#", "#@?#", "#$#", "#@$#", "#%#"] {
        if let Some(selector) = body.strip_prefix(marker) {
            return Some((sites, marker, selector));
        }
    }
    None
}

fn valid(s: &str) -> bool {
    if s.is_empty()
        || s.len() > 1024
        || !s.is_ascii()
        || s.starts_with("+js(")
        || s.starts_with('^')
        || s.contains(['{', '}'])
    {
        return false;
    }
    !s.contains(':')
        || ![
            ":has-text(",
            ":contains(",
            ":xpath(",
            ":upward(",
            ":nth-ancestor(",
            ":-abp-",
            ":matches-css",
            ":matches-attr",
            ":matches-path",
            ":matches-prop",
            ":matches-media",
            ":min-text-length(",
            ":watch-attr(",
            ":remove",
            ":style(",
            ":others(",
            ":if(",
            ":if-not(",
        ]
        .iter()
        .any(|token| s.contains(token))
}

#[derive(Default)]
struct Sites {
    everywhere: bool,
    sparing: BTreeSet<String>,
    only: BTreeSet<String>,
    spared: BTreeSet<String>,
    canceled: bool,
}

#[derive(Default)]
pub(super) struct Hides<'a> {
    order: Vec<&'a str>,
    sites: HashMap<&'a str, Sites>,
}

fn subdomain(site: &str, suffix: &str) -> bool {
    site.strip_suffix(suffix)
        .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with('.'))
}

impl<'a> Hides<'a> {
    pub(super) fn take(&mut self, domains: &str, marker: &str, selector: &'a str) -> Option<()> {
        let selector = selector.trim_matches([' ', '\t']);
        if !matches!(marker, "##" | "#@#") || !valid(selector) {
            return None;
        }
        let mut include = Vec::new();
        let mut exclude = Vec::new();
        for part in domains.split(',').filter(|s| !s.is_empty()) {
            let part = part.trim_matches([' ', '\t']);
            if let Some(rest) = part.strip_prefix('~') {
                exclude.push(domain(rest)?);
            } else {
                include.push(domain(part)?);
            }
        }
        if !exclude.is_empty() && (marker == "#@#" || !include.is_empty()) {
            return None;
        }
        let sites = self.sites.entry(selector).or_default();
        if marker == "#@#" {
            sites.canceled |= include.is_empty();
            sites.spared.extend(include);
        } else {
            if !sites.everywhere && sites.only.is_empty() && sites.sparing.is_empty() {
                self.order.push(selector);
            }
            sites.everywhere |= include.is_empty() && exclude.is_empty();
            sites.only.extend(include);
            sites.sparing.extend(exclude);
        }
        Some(())
    }

    pub(super) fn finish(mut self, rules: &mut Rules) {
        for selector in self.order {
            let Some(mut sites) = self.sites.remove(selector) else {
                continue;
            };
            if sites.canceled {
                continue;
            }
            let action = Action::Hide(selector.into());
            if sites.everywhere || !sites.sparing.is_empty() {
                if !sites.everywhere {
                    sites.spared.extend(sites.sparing);
                }
                let mut rule = Rule::new(action, ".*".into());
                rule.unless = !sites.spared.is_empty();
                rule.domains = sites.spared.into_iter().collect();
                rules.generic.push(Rc::new(rule));
            } else {
                let before = rules.blocks.order.len();
                for site in sites.only {
                    // A parent site rule would also hide its spared child.
                    if sites
                        .spared
                        .iter()
                        .chain(&rules.unhidden)
                        .any(|off| subdomain(&site, off) || subdomain(off, &site))
                    {
                        continue;
                    }
                    let rule = Rule::new(action.clone(), on_site(&site));
                    // Each (selector, site) pair is already unique.
                    rules.blocks.order.push(Rc::new(rule));
                    rules.sites.insert(site);
                }
                if rules.blocks.order.len() == before {
                    rules.skipped += 1;
                }
            }
        }
    }
}
