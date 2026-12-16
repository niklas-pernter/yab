//! One producer signal per SwiftTerm view. The existing signal lock orders
//! PTY output, display ticks, detach, reattachment and shutdown.
const DIRTY: u8 = 1;
const SHUTDOWN: u8 = 1 << 3;
const VIEW_UPDATE: u8 = 1 << 4;

#[repr(C)]
#[derive(Default)]
pub struct Signal {
    pending: u8,
    scheduled: bool,
    running: bool,
    suspended: bool,
    defer_updates: bool,
    shutdown: bool,
}

impl Signal {
    // A zero event rechecks existing work after configuration or a link stop.
    fn publish(&mut self, events: u8, connected: bool) -> bool {
        if events & SHUTDOWN != 0 {
            self.shutdown = true;
            self.pending = SHUTDOWN;
        } else if !self.shutdown {
            self.pending |= events;
        }
        if self.scheduled || !connected || self.pending == 0 {
            return false;
        }
        // A running display link drains on its next tick. A hidden view
        // drains on resume. Ordinary SwiftTerm delegates still need their
        // scroll callbacks while hidden unless the host explicitly opts in.
        let held = if self.suspended {
            DIRTY | if self.defer_updates { VIEW_UPDATE } else { 0 }
        } else if self.running {
            DIRTY | VIEW_UPDATE
        } else {
            0
        };
        if self.pending & !held == 0 {
            return false;
        }
        self.scheduled = true;
        true
    }

    fn take(&mut self) -> u8 {
        self.scheduled = false;
        std::mem::take(&mut self.pending)
    }
}

/// # Safety
/// Pass the view's initialized signal exclusively under its producer lock.
#[no_mangle]
pub unsafe extern "C" fn phantom_terminal_publish(
    signal: *mut Signal,
    events: u8,
    connected: bool,
) -> bool {
    unsafe { &mut *signal }.publish(events, connected)
}

/// # Safety
/// Pass the same signal under the producer lock. The host delivers outside it.
#[no_mangle]
pub unsafe extern "C" fn phantom_terminal_take(signal: *mut Signal) -> u8 {
    unsafe { &mut *signal }.take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_keeps_its_latest_frame_without_waking_the_window() {
        let mut s = Signal {
            running: true,
            defer_updates: true,
            ..Signal::default()
        };
        assert!(!s.publish(DIRTY, true));
        s.suspended = true;
        s.running = false;
        assert!(!s.publish(0, true));
        assert!(!s.publish(DIRTY | VIEW_UPDATE, true));
        assert!(!s.publish(DIRTY, true));
        s.suspended = false;
        assert_eq!(s.take(), DIRTY | VIEW_UPDATE);
        assert_eq!(s.take(), 0);
        assert!(s.publish(DIRTY, true));
        assert!(!s.publish(DIRTY, true));
        assert_eq!(s.take(), DIRTY);
    }

    #[test]
    fn delegates_ticks_and_shutdown_are_not_lost() {
        let mut s = Signal {
            suspended: true,
            ..Signal::default()
        };
        assert!(!s.publish(DIRTY, true));
        assert!(s.publish(DIRTY | VIEW_UPDATE, true));
        assert_eq!(s.take(), DIRTY | VIEW_UPDATE);
        s.defer_updates = true;
        assert!(!s.publish(DIRTY, true));
        assert!(s.publish(2, true)); // immediate tick
        assert_eq!(s.take(), DIRTY | 2);
        assert!(s.publish(SHUTDOWN, true));
        assert!(!s.publish(DIRTY, true));
        assert_eq!(s.take(), SHUTDOWN);
        assert!(!s.publish(DIRTY, true));
        assert_eq!(s.take(), 0);
    }

    #[test]
    fn stopped_link_and_late_sink_each_deliver_once() {
        let mut s = Signal::default();
        assert!(!s.publish(DIRTY, false));
        assert!(s.publish(0, true));
        assert_eq!(s.take(), DIRTY);
        s.running = true;
        assert!(!s.publish(VIEW_UPDATE | DIRTY, true));
        s.running = false;
        assert!(s.publish(0, true));
        assert!(!s.publish(0, true));
        assert_eq!(s.take(), VIEW_UPDATE | DIRTY);
    }
}
