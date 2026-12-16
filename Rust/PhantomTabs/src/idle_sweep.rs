//! Short-lived probe plans. The native host rechecks every selected
//! document during discard. Outcomes never survive one synchronous pass.
use super::{read, write, Sleeper};
use std::cmp::Reverse;

type Id = [u8; 16];
const UNKNOWN: u8 = 0;
const ELIGIBLE: u8 = 1;
const LAST_RESORT: u8 = 2;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Page {
    id: Id,
    idle: f64,
    status: u8,
    revisited: bool,
    bench: bool,
    pin: bool,
    kept: bool,
    placed: bool,
    shell: bool,
    refused: bool,
    chromium: bool,
}

#[repr(C)]
#[derive(Debug, Default)]
pub struct Plan {
    count: usize,
    local: usize,
    probe: bool,
}

impl Page {
    fn protected(&self) -> bool {
        self.shell || self.pin || (self.kept && !self.placed) || self.refused
    }

    fn rank(&self, slot: usize, recent: &[Id]) -> Sleeper {
        Sleeper {
            idle: self.idle,
            slot,
            recent: recent
                .iter()
                .position(|id| *id == self.id)
                .map_or(0, |i| i + 1),
            revisited: self.revisited,
            last_resort: self.bench || self.status == LAST_RESORT,
            ..Sleeper::default()
        }
    }
}

// A notification permission can demote an ordinary candidate to last
// resort. Check the best possible tier first, then reconsider all results.
// A tie needs every member's live verdict before comparing process weights.
// For recent tabs the oldest visit wins outright, ties in source order.
fn pressure(pages: &[Page], recent: &[Id], out: &mut [Sleeper]) -> Plan {
    let mut best = None;
    let mut plan = Plan::default();
    for (slot, page) in pages.iter().enumerate() {
        if page.protected() || page.status > LAST_RESORT {
            continue;
        }
        let row = page.rank(slot, recent);
        let probe = page.status == UNKNOWN;
        let order = (
            row.tier(),
            Reverse(row.recent),
            if row.recent == 0 { 0 } else { slot },
            !probe,
        );
        if best.is_some_and(|rank| order > rank) {
            continue;
        }
        if best != Some(order) {
            best = Some(order);
            plan.count = 0;
            plan.probe = probe;
        }
        out[plan.count] = row;
        plan.count += 1;
    }
    plan
}

// Timer candidates already arrived in idle order with recent tabs omitted.
// Keep that order within each engine, leaving the Chromium helper its own
// bounded batch without walking the native page list a second time.
fn idle(pages: &[Page], split: bool, out: &mut [Sleeper]) -> Plan {
    let ready = |page: &Page| !page.protected() && !page.bench && !page.revisited;
    let mut plan = Plan::default();
    for (slot, page) in pages.iter().enumerate() {
        if ready(page) && page.status == UNKNOWN {
            out[plan.count].slot = slot;
            plan.count += 1;
        }
    }
    if plan.count != 0 {
        plan.probe = true;
        return plan;
    }
    for (slot, page) in pages.iter().enumerate() {
        if ready(page) && page.status == ELIGIBLE && !(split && page.chromium) {
            out[plan.count].slot = slot;
            plan.count += 1;
        }
    }
    plan.local = plan.count;
    if split {
        for (slot, page) in pages.iter().enumerate() {
            if ready(page) && page.status == ELIGIBLE && page.chromium {
                out[plan.count].slot = slot;
                plan.count += 1;
            }
        }
    }
    plan
}

/// # Safety
/// Supply count readable pages, nrecent readable IDs and a disjoint,
/// initialized output array of at least count sleepers.
#[no_mangle]
pub unsafe extern "C" fn phantom_idle_sweep(
    pages: *const Page,
    count: usize,
    recent: *const Id,
    nrecent: usize,
    mode: u8,
    out: *mut Sleeper,
) -> Plan {
    let pages = unsafe { read(pages, count) };
    let out = unsafe { write(out, count) };
    match mode {
        0 | 1 => idle(pages, mode == 1, out),
        2 => pressure(pages, unsafe { read(recent, nrecent) }, out),
        _ => Plan::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(slot: u8) -> Page {
        Page {
            id: [slot; 16],
            idle: f64::from(slot),
            ..Page::default()
        }
    }

    #[test]
    fn timer_preserves_each_engine_order_and_never_probes_protected_pages() {
        let mut pages: Vec<_> = (0..11).map(page).collect();
        pages[0].pin = true;
        pages[1].kept = true;
        pages[2].shell = true;
        pages[3].bench = true;
        pages[4].revisited = true;
        pages[5].kept = true;
        pages[5].placed = true;
        pages[5].chromium = true;
        pages[8].chromium = true;
        let mut out = [Sleeper::default(); 11];
        let step = idle(&pages, true, &mut out);
        assert!(step.probe);
        assert_eq!(
            out[..step.count].iter().map(|r| r.slot).collect::<Vec<_>>(),
            [5, 6, 7, 8, 9, 10]
        );
        for row in &out[..step.count] {
            pages[row.slot].status = ELIGIBLE;
        }
        pages[7].status = LAST_RESORT;
        pages[9].status = 3;
        let step = idle(&pages, true, &mut out);
        assert!(!step.probe);
        assert_eq!((step.count, step.local), (4, 2));
        assert_eq!(
            out[..step.count].iter().map(|r| r.slot).collect::<Vec<_>>(),
            [6, 10, 5, 8]
        );
        let unsplit = idle(&pages, false, &mut out);
        assert_eq!(
            out[..unsplit.local]
                .iter()
                .map(|r| r.slot)
                .collect::<Vec<_>>(),
            [5, 6, 8, 10]
        );
    }

    #[test]
    fn a_notice_permission_can_change_which_tier_needs_checking() {
        let mut pages: Vec<_> = (0..5).map(page).collect();
        pages[0].bench = true;
        pages[2].revisited = true;
        pages[3].refused = true;
        let recent = [pages[4].id];
        let mut out = [Sleeper::default(); 5];
        let step = pressure(&pages, &recent, &mut out);
        assert_eq!((step.probe, step.count, out[0].slot), (true, 1, 1));
        pages[1].status = LAST_RESORT;
        let step = pressure(&pages, &recent, &mut out);
        assert_eq!((step.probe, step.count, out[0].slot), (true, 1, 2));
        pages[2].status = 3;
        let step = pressure(&pages, &recent, &mut out);
        assert_eq!((step.probe, step.count, out[0].slot), (true, 1, 0));
        pages[0].status = LAST_RESORT;
        let step = pressure(&pages, &recent, &mut out);
        assert_eq!(
            (step.probe, step.count, out[0].slot, out[1].slot),
            (false, 2, 0, 1)
        );
    }

    #[test]
    fn lazy_pressure_selection_matches_an_exhaustive_live_scan() {
        // Cover every combination of the three live outcomes on six pages.
        let mut templates: Vec<_> = (0..6).map(page).collect();
        templates[1].revisited = true;
        templates[3].bench = true;
        let recent = [templates[5].id, templates[4].id];
        for mut choices in 0..3usize.pow(6) {
            let mut pages = templates.clone();
            let mut statuses = Vec::new();
            let mut all = Vec::new();
            for (i, candidate) in pages.iter().enumerate() {
                let result = (choices % 3 + 1) as u8;
                choices /= 3;
                statuses.push(result);
                if result <= LAST_RESORT {
                    let mut row = candidate.rank(i, &recent);
                    row.last_resort |= result == LAST_RESORT;
                    row.bytes = (i % 2) as u64;
                    all.push(row);
                }
            }
            let mut out = [Sleeper::default(); 6];
            let selected = loop {
                let step = pressure(&pages, &recent, &mut out);
                if !step.probe {
                    for row in &mut out[..step.count] {
                        row.bytes = (row.slot % 2) as u64;
                    }
                    break crate::relief(&out[..step.count]);
                }
                assert!(step.count > 0);
                for row in &out[..step.count] {
                    assert_eq!(pages[row.slot].status, UNKNOWN);
                    pages[row.slot].status = statuses[row.slot];
                }
            };
            assert_eq!(selected, crate::relief(&all), "{statuses:?}");
        }
    }
}
