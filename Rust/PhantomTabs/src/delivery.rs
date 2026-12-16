//! Download events for WebExtension pages and sleeping workers. Callers lend
//! payload slots. No WebKit references or paths are stored in this queue.
use std::collections::{HashMap, VecDeque};

const SECOND: u64 = 1_000_000_000;
const LONG_POLL: u64 = 25 * SECOND;
const ACK_GRACE: u64 = 3 * SECOND;

#[repr(C)]
pub struct Published {
    seq: u64,
    slot: usize,
    flush: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Question {
    // Zero means the answer is already available.
    token: u64,
    after: u64,
    target: u64,
}

#[repr(C)]
pub struct Replies {
    wake: u64,
    deadline: u64,
    count: usize,
}

#[derive(Default)]
struct Worker {
    heard: u64,
    contexts: HashMap<u64, u64>,
}

#[derive(Default)]
pub struct Delivery {
    seq: u64,
    targets: Vec<u64>,
    workers: HashMap<u64, Worker>,
    next: u64,
    waiting: VecDeque<(u64, Question)>,
    pending: bool,
    wakes: VecDeque<(u64, u64)>,
}

impl Delivery {
    fn new(capacity: usize) -> Self {
        Self {
            targets: vec![0; capacity],
            ..Default::default()
        }
    }

    fn slot(&self, seq: u64) -> usize {
        (seq - 1) as usize % self.targets.len()
    }

    fn emit(&mut self, target: u64) -> Published {
        self.seq += 1;
        let slot = self.slot(self.seq);
        self.targets[slot] = target;
        Published {
            seq: self.seq,
            slot,
            flush: !std::mem::replace(&mut self.pending, true),
        }
    }

    fn slots(&self, question: Question, out: &mut [usize]) -> usize {
        let start = question
            .after
            .max(self.seq.saturating_sub(self.targets.len() as u64));
        let mut count = 0;
        for index in start..self.seq {
            let slot = self.slot(index + 1);
            let owner = self.targets[slot];
            if owner == 0 || owner == question.target {
                out[count] = slot;
                count += 1;
            }
        }
        count
    }

    fn poll(
        &mut self,
        now: u64,
        target: u64,
        worker: u64,
        after: Option<u64>,
        naming: bool,
    ) -> Question {
        let mut q = Question {
            target,
            after: self.seq,
            token: 0,
        };
        if worker == 0 && after.is_none() {
            // New pages start at the current mark, without long polling.
            return q;
        }
        let after = after.map(|n| n.min(self.seq));
        if worker != 0 {
            // The next request acknowledges the previous delivery. A worker
            // can go away before a returned answer reaches JavaScript.
            let initial = if naming { 0 } else { self.seq };
            let previous = self.workers.get(&worker).and_then(|state| {
                if target == 0 || state.contexts.is_empty() {
                    Some(state.heard)
                } else {
                    state.contexts.get(&target).copied()
                }
            });
            let state = self.workers.entry(worker).or_default();
            q.after = after.or(previous).unwrap_or(initial);
            let heard = state.contexts.entry(target).or_default();
            *heard = (*heard).max(q.after);
            state.heard = state.heard.max(q.after);
        } else if let Some(n) = after {
            q.after = n;
        }
        if q.after == self.seq {
            self.next += 1;
            q.token = self.next;
            self.waiting.push_back((now.saturating_add(LONG_POLL), q));
        }
        q
    }

    fn deadline(&self) -> u64 {
        self.waiting
            .front()
            .map(|w| w.0)
            .into_iter()
            .chain(self.wakes.front().map(|w| w.0))
            .min()
            .unwrap_or(0)
    }

    fn tick(&mut self, now: u64, listeners: bool, out: &mut [Question]) -> Replies {
        if !listeners {
            self.wakes.clear();
        } else if self.pending {
            self.wakes
                .push_back((now.saturating_add(ACK_GRACE), self.seq));
        }
        self.pending = false;
        let mut wake = 0;
        while let Some(&(deadline, seq)) = self.wakes.front() {
            if deadline > now {
                break;
            }
            self.wakes.pop_front();
            wake = seq;
        }
        let mut count = 0;
        // Arrival times and cursors are monotone. A poll that started
        // between publication and this flush may already be up to date.
        while let Some(&(deadline, q)) = self.waiting.front() {
            if deadline > now && q.after == self.seq {
                break;
            }
            self.waiting.pop_front();
            out[count] = q;
            count += 1;
        }
        Replies {
            wake,
            deadline: self.deadline(),
            count,
        }
    }

    fn wake(&mut self, worker: u64, through: u64) -> bool {
        let state = self.workers.entry(worker).or_default();
        if state.heard >= through {
            return false;
        }
        // A registered worker that was asleep at startup can replay the
        // retained events even if it has never asked in this process.
        true
    }
}

#[no_mangle]
pub extern "C" fn phantom_delivery_new(capacity: usize) -> *mut Delivery {
    if capacity == 0 {
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new(Delivery::new(capacity)))
}

/// # Safety
/// Return the main actor's queue exactly once, after its last call.
#[no_mangle]
pub unsafe extern "C" fn phantom_delivery_free(q: *mut Delivery) {
    drop(Box::from_raw(q));
}

/// # Safety
/// Pass an exclusive live queue. Store the payload at the returned slot before polling.
#[no_mangle]
pub unsafe extern "C" fn phantom_delivery_emit(q: &mut Delivery, target: u64) -> Published {
    q.emit(target)
}

/// # Safety
/// Pass an exclusive live queue and monotonic uptime in nanoseconds.
#[no_mangle]
pub unsafe extern "C" fn phantom_delivery_poll(
    q: &mut Delivery,
    now: u64,
    target: u64,
    worker: u64,
    after: u64,
    has_after: bool,
    naming: bool,
) -> Question {
    q.poll(now, target, worker, has_after.then_some(after), naming)
}

/// # Safety
/// Borrow a live queue without mutation.
#[no_mangle]
pub unsafe extern "C" fn phantom_delivery_deadline(q: &Delivery) -> u64 {
    q.deadline()
}

/// # Safety
/// Pass an exclusive queue, monotonic uptime and a separate output buffer
/// with one writable entry per pending continuation.
#[no_mangle]
pub unsafe extern "C" fn phantom_delivery_tick(
    q: &mut Delivery,
    now: u64,
    listeners: bool,
    out: *mut Question,
    capacity: usize,
) -> Replies {
    if capacity < q.waiting.len() {
        return Replies {
            wake: 0,
            deadline: q.deadline(),
            count: usize::MAX,
        };
    }
    q.tick(now, listeners, crate::write(out, capacity))
}

/// # Safety
/// Borrow a live queue and lend a disjoint writable array matching ring capacity.
#[no_mangle]
pub unsafe extern "C" fn phantom_delivery_slots(
    q: &Delivery,
    question: Question,
    out: *mut usize,
    capacity: usize,
) -> usize {
    if capacity < q.targets.len() {
        return usize::MAX;
    }
    q.slots(question, crate::write(out, capacity))
}

/// # Safety
/// Pass an exclusive live queue and a registered worker ID.
#[no_mangle]
pub unsafe extern "C" fn phantom_delivery_wake(
    q: &mut Delivery,
    worker: u64,
    through: u64,
) -> bool {
    q.wake(worker, through)
}

/// # Safety
/// Pass an exclusive live queue.
#[no_mangle]
pub unsafe extern "C" fn phantom_delivery_forget(q: &mut Delivery, worker: u64) {
    q.workers.remove(&worker);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burst_has_one_flush_one_deadline_and_only_unacknowledged_workers_wake() {
        let mut q = Delivery::new(400);
        let first = q.poll(0, 11, 1, None, false);
        let second = q.poll(1, 11, 2, None, false);
        for i in 0..500 {
            assert_eq!(q.emit(0).flush, i == 0);
        }
        let later = q.poll(2, 11, 0, Some(500), false);
        let mut answers = [Question::default(); 3];
        let batch = q.tick(3, true, &mut answers);
        assert_eq!(batch.count, 2);
        assert_eq!(&answers[..2], &[first, second]);
        assert_eq!(batch.deadline, 3 + ACK_GRACE);
        let next = q.poll(4, 11, 1, Some(500), false);
        assert_eq!(q.tick(ACK_GRACE, true, &mut answers).wake, 0);
        let wake = q.tick(3 + ACK_GRACE, true, &mut answers);
        assert_eq!(wake.wake, 500);
        assert!(!q.wake(1, wake.wake));
        assert!(q.wake(2, wake.wake));
        assert_eq!(wake.deadline, 2 + LONG_POLL);
        assert_eq!(q.tick(2 + LONG_POLL, true, &mut answers).count, 1);
        assert_eq!(answers[0], later);
        assert_eq!(q.tick(4 + LONG_POLL, true, &mut answers).count, 1);
        assert_eq!(answers[0], next);
        assert_eq!(q.deadline(), 0);
    }

    #[test]
    fn wrap_keeps_broadcasts_and_scoped_events_in_publication_order() {
        let mut q = Delivery::new(4);
        for target in [1, 2, 0, 1, 2, 0] {
            q.emit(target);
        }
        let mut slots = [0; 4];
        for (target, expected) in [(1, vec![2, 3, 1]), (2, vec![2, 0, 1]), (0, vec![2, 1])] {
            let question = q.poll(0, target, 0, Some(0), false);
            let count = q.slots(question, &mut slots);
            assert_eq!(&slots[..count], expected);
        }
        let page = q.poll(0, 2, 0, None, true);
        assert_eq!(page.token, 0);
        assert_eq!(q.slots(page, &mut slots), 0);
        assert_eq!(q.tick(1, false, &mut []).deadline, 0);
    }

    #[test]
    fn replay_uses_the_last_ack_in_that_context_and_forget_drops_it() {
        let mut q = Delivery::new(4);
        q.emit(0);
        q.emit(1);
        q.poll(0, 1, 7, Some(0), false);
        q.poll(1, 2, 7, Some(1), false);
        assert_eq!(q.poll(2, 1, 7, None, false).after, 0);
        assert_eq!(q.poll(2, 2, 7, None, false).after, 1);
        unsafe { phantom_delivery_forget(&mut q, 7) };
        assert_eq!(q.poll(3, 2, 7, None, false).after, 2);
        assert_eq!(q.poll(4, 2, 8, None, true).after, 0);
        assert!(q.wake(9, 2));
        assert_eq!(q.poll(5, 2, 9, None, false).after, 0);
    }

    #[test]
    fn missed_deadlines_coalesce_without_waking_for_later_events() {
        let mut q = Delivery::new(8);
        for i in 0..3 {
            assert!(q.emit(0).flush);
            q.tick(i * SECOND, true, &mut []);
        }
        let batch = q.tick(4 * SECOND, true, &mut []);
        assert_eq!(batch.wake, 2);
        assert_eq!(batch.deadline, 5 * SECOND);
        let cleared = q.tick(5 * SECOND, false, &mut []);
        assert_eq!((cleared.wake, cleared.deadline), (0, 0));
    }
}
