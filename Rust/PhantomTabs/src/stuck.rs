//! Responsiveness and memory decisions. Native callers own each process,
//! sample its counters and check every live sibling before taking action.

#[repr(C)]
#[derive(Default)]
pub struct Probe {
    token: [u8; 16],
    strikes: usize,
    asking: bool,
}

impl Probe {
    fn event(
        &mut self,
        token: [u8; 16],
        event: u8,
        current: bool,
        elapsed: f64,
        patience: f64,
        limit: usize,
    ) -> u8 {
        if event == 0 {
            if self.asking {
                return 0;
            }
            self.asking = true;
            self.token = token;
            return 1;
        }
        if !self.asking || self.token != token {
            return 0;
        }
        self.asking = false;
        if !current || event == 1 {
            self.strikes = 0;
            return if current { 2 } else { 5 };
        }
        // A callback delayed by main-thread work is not a failed page.
        if event != 2
            || !elapsed.is_finite()
            || !patience.is_finite()
            || elapsed < 0.
            || patience <= 0.
            || elapsed >= patience + 1.
            || limit == 0
        {
            self.strikes = 0;
            return 5;
        }
        self.strikes = self.strikes.saturating_add(1);
        if self.strikes < limit {
            3
        } else {
            self.strikes = 0;
            4
        }
    }
}

/// # Safety
/// Lend an exclusive initialized probe and one disjoint readable token.
#[no_mangle]
pub unsafe extern "C" fn phantom_stuck_probe(
    probe: *mut Probe,
    token: *const [u8; 16],
    event: u8,
    current: bool,
    elapsed: f64,
    patience: f64,
    limit: usize,
) -> u8 {
    unsafe { &mut *probe }.event(unsafe { *token }, event, current, elapsed, patience, limit)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Window {
    dev: bool,
    visible: bool,
    page: bool,
    dialog: bool,
    process: bool,
    gpu: bool,
    reuse: bool,
}

#[no_mangle]
pub extern "C" fn phantom_stuck_window(w: Window) -> u8 {
    match () {
        _ if w.dev => 1,
        _ if !w.visible => 2,
        _ if !w.page => 3,
        _ if w.dialog => 4,
        _ if !w.process => 5,
        _ if !w.gpu => 6,
        _ if !w.reuse => 7,
        _ => 0,
    }
}

#[repr(C)]
#[derive(Default)]
pub struct Front {
    page: f64,
    gpu: f64,
    action: u8,
}

#[no_mangle]
pub extern "C" fn phantom_stuck_front(
    span: f64,
    page_cpu: f64,
    gpu_cpu: f64,
    waiting: f64,
    since_end: f64,
    rest: f64,
) -> Front {
    // Process replacement or a clock reset cannot justify resetting the GPU.
    if !span.is_finite()
        || span <= 0.
        || !page_cpu.is_finite()
        || page_cpu < 0.
        || !gpu_cpu.is_finite()
        || gpu_cpu < 0.
        || !waiting.is_finite()
        || waiting <= 0.
        || since_end.is_nan()
        || !rest.is_finite()
        || rest < 0.
    {
        return Front::default();
    }
    let page = page_cpu / span;
    let gpu = gpu_cpu / span;
    let action = if page >= waiting {
        1
    } else if gpu >= waiting {
        2
    } else if since_end < rest {
        3
    } else {
        4
    };
    Front { page, gpu, action }
}

#[no_mangle]
pub extern "C" fn phantom_stuck_memory(
    bytes: u64,
    limit: u64,
    worker: bool,
    history: bool,
    since_reload: f64,
    checked: bool,
    safe: bool,
) -> u8 {
    if bytes <= limit || limit == 0 {
        return 0;
    }
    if !worker {
        return if !checked {
            1
        } else if safe {
            5
        } else {
            0
        };
    }
    if !history {
        return 2;
    }
    if since_reload.is_nan() || since_reload < 0. {
        return 0;
    }
    let again = since_reload < 600.;
    // An endlessly loading worker may exceed twice the budget. Even in
    // that case, a draft, a call or a protected sibling always vetoes it.
    if !checked {
        return if again || bytes / 2 >= limit { 4 } else { 3 };
    }
    if !safe {
        0
    } else if again {
        7
    } else {
        6
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_requires_two_matching_live_attempts() {
        let mut p = Probe::default();
        let event = |p: &mut Probe, id, kind, current, elapsed| {
            p.event([id; 16], kind, current, elapsed, 10., 2)
        };
        assert_eq!(event(&mut p, 1, 0, true, 0.), 1);
        assert_eq!(event(&mut p, 2, 0, true, 0.), 0);
        assert_eq!(event(&mut p, 1, 2, true, 10.), 3);
        assert_eq!(p.strikes, 1);
        assert_eq!(event(&mut p, 2, 0, true, 0.), 1);
        assert_eq!(event(&mut p, 1, 1, true, 0.), 0);
        assert!(p.asking);
        assert_eq!(event(&mut p, 2, 2, true, 10.1), 4);
        assert!(!p.asking && p.strikes == 0);
        assert_eq!(event(&mut p, 2, 2, true, 10.1), 0);
    }

    #[test]
    fn lateness_navigation_and_answers_cancel_a_strike() {
        for (event, current, elapsed, answer) in [
            (2, true, 11., 5),
            (2, false, 10., 5),
            (1, true, 0., 2),
            (2, true, f64::NAN, 5),
        ] {
            let mut p = Probe {
                strikes: 1,
                asking: true,
                ..Default::default()
            };
            assert_eq!(p.event([0; 16], event, current, elapsed, 10., 2), answer);
            assert_eq!(p.strikes, 0);
            assert!(!p.asking);
        }
    }

    #[test]
    fn foreground_requires_valid_counters_quiet_work_and_a_rested_gpu() {
        let front = |page, gpu, since| phantom_stuck_front(20., page, gpu, 0.05, since, 300.);
        assert_eq!(front(1., 0., 400.).action, 1);
        assert_eq!(front(0., 1., 400.).action, 2);
        assert_eq!(front(0., 0., 299.).action, 3);
        assert_eq!(front(0., 0., 300.).action, 4);
        assert_eq!(front(0., 0., f64::INFINITY).action, 4);
        assert_eq!(front(-0.01, 0., 300.).action, 0);
        assert_eq!(front(0., f64::NAN, 300.).action, 0);
    }

    #[test]
    fn window_gate_preserves_skip_order_and_resamples_on_change() {
        let mut w = Window {
            dev: true,
            ..Default::default()
        };
        assert_eq!(phantom_stuck_window(w), 1);
        w.dev = false;
        assert_eq!(phantom_stuck_window(w), 2);
        w.visible = true;
        assert_eq!(phantom_stuck_window(w), 3);
        w.page = true;
        w.dialog = true;
        assert_eq!(phantom_stuck_window(w), 4);
        w.dialog = false;
        assert_eq!(phantom_stuck_window(w), 5);
        w.process = true;
        assert_eq!(phantom_stuck_window(w), 6);
        w.gpu = true;
        assert_eq!(phantom_stuck_window(w), 7);
        w.reuse = true;
        assert_eq!(phantom_stuck_window(w), 0);
    }

    #[test]
    fn safety_veto_applies_to_every_group_even_at_twice_the_limit() {
        let choose = |size, worker, history, elapsed, checked, safe| {
            phantom_stuck_memory(size, 100, worker, history, elapsed, checked, safe)
        };
        assert_eq!(choose(100, false, false, 0., false, false), 0);
        assert_eq!(choose(101, false, false, 0., false, false), 1);
        assert_eq!(choose(101, false, true, 0., true, true), 5);
        assert_eq!(choose(101, true, false, 0., false, false), 2);
        assert_eq!(choose(199, true, true, 600., false, false), 3);
        assert_eq!(choose(200, true, true, 600., false, false), 4);
        assert_eq!(choose(101, true, true, 599., false, false), 4);
        assert_eq!(choose(101, true, true, 599., true, true), 7);
        assert_eq!(choose(101, true, true, 600., true, true), 6);
        for worker in [true, false] {
            for elapsed in [1., f64::INFINITY] {
                assert_eq!(choose(u64::MAX, worker, true, elapsed, true, false), 0);
            }
        }
    }
}
