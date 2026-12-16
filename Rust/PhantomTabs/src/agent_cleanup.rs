//! Agent page lifetimes on the host's awake clock. Only task generations,
//! tab IDs, timing and activity flags survive a scan.
use super::{compact, write, Pair};
use std::collections::HashMap;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Observation {
    identity: Pair,
    request: u64,
    immediate: bool,
    looked: bool,
    blocked: bool,
    loading: bool,
}

struct Wait {
    generation: [u8; 16],
    since: f64,
    loading: Option<f64>,
    protected: bool,
    deferred: bool,
    unsure: bool,
    request: u64,
    interval: f64,
    immediate: bool,
    slot: Option<usize>,
}

impl Wait {
    fn new(generation: [u8; 16], now: f64) -> Self {
        Self {
            generation,
            since: now,
            loading: None,
            protected: false,
            deferred: false,
            unsure: false,
            request: 0,
            interval: 0.,
            immediate: false,
            slot: None,
        }
    }

    fn restart(&mut self, now: f64) {
        self.since = now;
        self.deferred = true;
        self.request = 0;
        self.unsure = false;
    }

    fn loading_blocks(&self, now: f64, interval: f64) -> bool {
        self.loading
            .is_none_or(|start| interval <= 0. || now - start < interval)
    }

    fn observe(&mut self, row: Observation, now: f64, interval: f64) -> bool {
        if row.loading {
            self.loading.get_or_insert(now);
        } else {
            self.loading = None;
        }
        // Loading alone holds a page for one interval. Leaving a protected
        // state starts a new full interval, even for immediate subagents.
        let protected = row.blocked || (row.loading && self.loading_blocks(now, interval));
        if row.looked || protected || self.protected {
            self.restart(now);
        }
        self.protected = protected;
        self.immediate = row.immediate && !self.deferred;
        !protected
            && self.request == 0
            && interval > 0.
            && interval.is_finite()
            && now - self.since >= if self.immediate { 0. } else { interval }
    }

    fn reply(&mut self, now: f64, interval: f64, valid: bool, loading: bool, answer: u8) -> u8 {
        self.request = 0;
        if !valid
            || self.interval != interval
            || !now.is_finite()
            || now < self.since
            || (loading && self.loading_blocks(now, interval))
        {
            self.restart(now);
            return 0;
        }
        // A positive draft or activity signal always wins. Preserve the
        // two unanswered checks rule, separated by a full wait.
        if answer == 1 || (answer == 0 && self.unsure) {
            return if self.immediate { 2 } else { 1 };
        }
        self.restart(now);
        self.unsure = answer == 0;
        0
    }
}

#[derive(Default)]
pub struct Scheduler {
    tabs: HashMap<[u8; 16], Wait>,
    serial: u64,
}

impl Scheduler {
    fn scan(&mut self, rows: &mut [Observation], now: f64, interval: f64, sweep: bool) {
        for i in 0..rows.len() {
            rows[i].request = 0;
            let row = rows[i];
            let id = row.identity;
            let wait = self
                .tabs
                .entry(id.first)
                .or_insert_with(|| Wait::new(id.second, now));
            // Window handoff can briefly report the same ID twice. Neither
            // view can safely be inspected or closed in this snapshot.
            if let Some(first) = wait.slot {
                rows[first].request = 0;
                wait.restart(now);
                wait.protected = true;
                continue;
            }
            if wait.generation != id.second {
                *wait = Wait::new(id.second, now);
            }
            wait.slot = Some(i);
            if wait.observe(row, now, interval) && sweep && now.is_finite() {
                let Some(token) = self.serial.checked_add(1) else {
                    continue;
                };
                self.serial = token;
                wait.request = token;
                wait.interval = interval;
                rows[i].request = token;
            }
        }
        self.tabs.retain(|_, wait| wait.slot.take().is_some());
    }

    fn current(&mut self, id: Pair) -> Option<&mut Wait> {
        self.tabs
            .get_mut(&id.first)
            .filter(|w| w.generation == id.second)
    }
}

#[no_mangle]
pub extern "C" fn phantom_agent_cleanup_new() -> *mut Scheduler {
    Box::into_raw(Box::new(Scheduler::default()))
}

/// # Safety
/// Release a scheduler returned by phantom_agent_cleanup_new exactly once.
#[no_mangle]
pub unsafe extern "C" fn phantom_agent_cleanup_free(ptr: *mut Scheduler) {
    if !ptr.is_null() {
        drop(unsafe { Box::from_raw(ptr) });
    }
}

/// # Safety
/// Exclusively borrow a live scheduler and count disjoint writable observations.
#[no_mangle]
pub unsafe extern "C" fn phantom_agent_cleanup_scan(
    ptr: *mut Scheduler,
    rows: *mut Observation,
    count: usize,
    now: f64,
    interval: f64,
    sweep: bool,
) {
    let scheduler = unsafe { &mut *ptr };
    scheduler.scan(unsafe { write(rows, count) }, now, interval, sweep)
}

/// # Safety
/// Exclusively borrow a live scheduler.
#[no_mangle]
pub unsafe extern "C" fn phantom_agent_cleanup_reset(ptr: *mut Scheduler, now: f64) {
    for wait in unsafe { &mut *ptr }.tabs.values_mut() {
        wait.restart(now);
    }
}

/// # Safety
/// Exclusively borrow a live scheduler.
#[no_mangle]
pub unsafe extern "C" fn phantom_agent_cleanup_acted(
    ptr: *mut Scheduler,
    id: Pair,
    now: f64,
) -> bool {
    let Some(wait) = (unsafe { &mut *ptr }).current(id) else {
        return false;
    };
    wait.restart(now);
    true
}

/// # Safety
/// Exclusively borrow a live scheduler. Permission and document checks are
/// sampled by the host at the time the answer arrives.
#[no_mangle]
pub unsafe extern "C" fn phantom_agent_cleanup_reply(
    ptr: *mut Scheduler,
    id: Pair,
    request: u64,
    now: f64,
    interval: f64,
    valid: bool,
    loading: bool,
    answer: u8,
) -> u8 {
    let Some(wait) = (unsafe { &mut *ptr }).current(id) else {
        return 0;
    };
    if request == 0 || wait.request != request {
        return 0;
    }
    wait.reply(now, interval, valid, loading, answer)
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AgentPage {
    idle: f64,
    slot: usize,
    protected_page: bool,
}

/// # Safety
/// Lend count initialized writable records, excluding the page just opened.
#[no_mangle]
pub unsafe extern "C" fn phantom_agent_awake(
    pages: *mut AgentPage,
    count: usize,
    limit: usize,
    busy: f64,
) -> usize {
    let over = count.saturating_add(1).saturating_sub(limit);
    if over == 0 {
        return 0;
    }
    let pages = compact(unsafe { write(pages, count) }, |p| {
        !p.protected_page && p.idle > busy
    });
    let oldest =
        |a: &AgentPage, b: &AgentPage| b.idle.total_cmp(&a.idle).then_with(|| a.slot.cmp(&b.slot));
    if over < pages.len() {
        pages.select_nth_unstable_by(over, oldest);
    }
    let take = over.min(pages.len());
    pages[..take].sort_unstable_by(oldest);
    take
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: u8) -> Observation {
        Observation {
            identity: Pair {
                first: [id; 16],
                second: [10; 16],
            },
            request: 0,
            immediate: false,
            looked: false,
            blocked: false,
            loading: false,
        }
    }

    fn answer(s: &mut Scheduler, row: Observation, now: f64, answer: u8) -> u8 {
        unsafe {
            phantom_agent_cleanup_reply(
                s,
                row.identity,
                row.request,
                now,
                900.,
                true,
                row.loading,
                answer,
            )
        }
    }

    #[test]
    fn generation_and_request_tokens_cannot_close_a_different_visit() {
        let mut s = Scheduler::default();
        let mut rows = [tab(1), tab(2)];
        s.scan(&mut rows, 0., 900., false);
        s.scan(&mut rows, 900., 900., true);
        let first = rows;
        assert!(first.iter().all(|r| r.request != 0));
        rows[0].identity.second = [11; 16];
        rows[1].blocked = true;
        s.scan(&mut rows, 901., 900., false);
        rows[1].blocked = false;
        s.scan(&mut rows, 902., 900., false);
        s.scan(&mut rows, 1802., 900., true);
        for (old, new) in first.into_iter().zip(rows) {
            assert_eq!(answer(&mut s, old, 1802., 1), 0);
            assert_eq!(answer(&mut s, new, 1802., 1), 1);
            assert_eq!(answer(&mut s, new, 1802., 1), 0);
        }
    }

    #[test]
    fn immediate_respects_activity_loading_and_protection() {
        let mut s = Scheduler::default();
        let mut rows = [tab(1), tab(2), tab(3)];
        rows.iter_mut().for_each(|row| row.immediate = true);
        rows[1].loading = true;
        rows[2].blocked = true;
        s.scan(&mut rows, 0., 900., true);
        assert_eq!(answer(&mut s, rows[0], 0., 1), 2);
        assert_eq!(rows[1].request, 0);
        assert_eq!(rows[2].request, 0);
        rows[2].blocked = false;
        s.scan(&mut rows[1..], 900., 900., true);
        assert_eq!(rows[1].request, 0);
        assert_eq!(rows[2].request, 0);
        assert!(unsafe { phantom_agent_cleanup_acted(&mut s, rows[2].identity, 1200.) });
        s.scan(&mut rows[1..], 1800., 900., true);
        assert_eq!(answer(&mut s, rows[1], 1800., 1), 1);
        assert_eq!(rows[2].request, 0);
        s.scan(&mut rows[2..], 2100., 900., true);
        assert_eq!(answer(&mut s, rows[2], 2100., 1), 1);
    }

    #[test]
    fn unknowns_require_two_intervals_and_a_known_draft_resets_the_count() {
        let mut s = Scheduler::default();
        let mut rows = [tab(1)];
        s.scan(&mut rows, 0., 900., false);
        for (i, code) in [0, 2, 0, 0].into_iter().enumerate() {
            let now = (i + 1) as f64 * 900.;
            s.scan(&mut rows, now - 1., 900., true);
            assert_eq!(rows[0].request, 0);
            s.scan(&mut rows, now, 900., true);
            assert_ne!(rows[0].request, 0);
            assert_eq!(answer(&mut s, rows[0], now, code), u8::from(i == 3));
        }
    }

    #[test]
    fn settings_handoffs_and_missing_rows_invalidate_pending_work() {
        let mut s = Scheduler::default();
        let mut rows = [tab(1), tab(1)];
        s.scan(&mut rows[..1], 0., 900., false);
        s.scan(&mut rows[..1], 900., 900., true);
        let stale = rows[0];
        unsafe { phantom_agent_cleanup_reset(&mut s, 900.) }
        assert_eq!(answer(&mut s, stale, 900., 1), 0);
        s.scan(&mut rows[..1], 1800., 0., true);
        assert_eq!(rows[0].request, 0);
        s.scan(&mut rows, 1800., 900., true);
        assert!(rows.iter().all(|r| r.request == 0));
        s.scan(&mut rows[..1], 2700., 900., true);
        assert_eq!(rows[0].request, 0);
        s.scan(&mut [], 2701., 900., false);
        assert!(s.tabs.is_empty());
    }

    #[test]
    fn awake_budget_preserves_recent_and_protected_siblings_and_stable_ties() {
        let mut pages = [20., 90., 45., 45., 21.].map(|idle| AgentPage {
            idle,
            slot: 0,
            protected_page: idle == 90.,
        });
        for (i, page) in pages.iter_mut().enumerate() {
            page.slot = i;
        }
        let count = unsafe { phantom_agent_awake(pages.as_mut_ptr(), pages.len(), 4, 20.) };
        assert_eq!(count, 2);
        assert_eq!(pages[0].slot, 2);
        assert_eq!(pages[1].slot, 3);
    }
}
