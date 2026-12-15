//! Per-window transfer batching and a process-wide Dock summary.
//! No URLs, object pointers, file handles or resume data enter this path.
use super::{read, write};
use std::{collections::HashMap, sync::Mutex};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    token: u64,
    got: i64,
    total: i64,
    fraction: f64,
    known: bool,
}

#[derive(Default)]
struct Transfer {
    latest: Option<Sample>,
    changed: bool,
}

#[derive(Default)]
pub struct Transfers {
    next: u64,
    active: HashMap<u64, Transfer>,
    scheduled: bool,
}

impl Transfers {
    fn start(&mut self) -> u64 {
        self.next += 1;
        self.active.insert(self.next, Transfer::default());
        self.next
    }

    fn update(&mut self, sample: Sample) -> bool {
        let Some(transfer) = self.active.get_mut(&sample.token) else {
            return false;
        };
        if transfer.latest == Some(sample) {
            return false;
        }
        transfer.latest = Some(sample);
        transfer.changed = true;
        // The first worker schedules one delivery for *all* downloads.
        // Flushing early on an arrival must not arm another timer.
        !std::mem::replace(&mut self.scheduled, true)
    }

    fn drain(&mut self, timer: bool, out: &mut [Sample]) -> usize {
        if out.len() < self.active.len() {
            return usize::MAX;
        }
        if timer {
            self.scheduled = false;
        }
        let mut n = 0;
        for transfer in self.active.values_mut() {
            if std::mem::take(&mut transfer.changed) {
                if let Some(sample) = transfer.latest {
                    out[n] = sample;
                    n += 1;
                }
            }
        }
        n
    }
}

// All accesses share one short Rust lock. No caller callbacks, Swift
// allocations or Progress/KVO queries occur under the lock.
#[no_mangle]
pub extern "C" fn phantom_downloads_new() -> *mut Mutex<Transfers> {
    Box::into_raw(Box::default())
}

/// # Safety
/// Return the queue exactly once, after all observers have let go of it.
#[no_mangle]
pub unsafe extern "C" fn phantom_downloads_free(q: *mut Mutex<Transfers>) {
    drop(Box::from_raw(q));
}

/// # Safety
/// Borrow a live queue. Only the main actor registers and retires tokens.
#[no_mangle]
pub unsafe extern "C" fn phantom_downloads_start(q: *const Mutex<Transfers>) -> u64 {
    (*q).lock().unwrap().start()
}

/// # Safety
/// Borrow a live queue. Late callbacks with this token will be ignored.
#[no_mangle]
pub unsafe extern "C" fn phantom_downloads_stop(q: *const Mutex<Transfers>, token: u64) {
    (*q).lock().unwrap().active.remove(&token);
}

/// # Safety
/// Borrow a live queue. May be called by concurrent observers.
#[no_mangle]
pub unsafe extern "C" fn phantom_downloads_offer(
    q: *const Mutex<Transfers>,
    sample: Sample,
) -> bool {
    (*q).lock().unwrap().update(sample)
}

/// # Safety
/// Lend a live queue and capacity independent initialized samples on the
/// main actor. A short buffer is rejected without consuming any updates.
#[no_mangle]
pub unsafe extern "C" fn phantom_downloads_drain(
    q: *const Mutex<Transfers>,
    timer: bool,
    out: *mut Sample,
    capacity: usize,
) -> usize {
    (*q).lock().unwrap().drain(timer, write(out, capacity))
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Bytes {
    got: i64,
    total: i64,
}

// Keep one subtotal per nonempty window. Unknown-size downloads keep
// the bar visible but never dilute the percentage of the known ones.
#[derive(Clone, Copy, Default)]
struct Sum {
    got: u128,
    total: u128,
}

impl Sum {
    fn of(items: &[Bytes]) -> Self {
        let mut sum = Self::default();
        for item in items.iter().filter(|item| item.total > 0) {
            sum.got += item.got.clamp(0, item.total) as u128;
            sum.total += item.total as u128;
        }
        sum
    }

    fn fraction(self) -> f64 {
        if self.total == 0 {
            return 0.0;
        }
        (self.got as f64 / self.total as f64 * 200.0).floor() / 200.0
    }
}

#[derive(Default)]
pub struct Dock {
    windows: HashMap<usize, Sum>,
    all: Sum,
}

impl Dock {
    fn report(&mut self, key: usize, items: &[Bytes]) -> f64 {
        let old = if items.is_empty() {
            self.windows.remove(&key)
        } else {
            let next = Sum::of(items);
            self.all.got += next.got;
            self.all.total += next.total;
            self.windows.insert(key, next)
        };
        if let Some(old) = old {
            self.all.got -= old.got;
            self.all.total -= old.total;
        }
        if self.windows.is_empty() {
            f64::NAN
        } else {
            self.all.fraction()
        }
    }
}

#[no_mangle]
pub extern "C" fn phantom_dock_new() -> *mut Dock {
    Box::into_raw(Box::default())
}

/// # Safety
/// Release each Dock index once after the last window has stopped using it.
#[no_mangle]
pub unsafe extern "C" fn phantom_dock_free(dock: *mut Dock) {
    drop(Box::from_raw(dock));
}

/// # Safety
/// Lend a unique Dock index and count immutable download records. A null
/// index computes a standalone fraction without affecting any live window.
#[no_mangle]
pub unsafe extern "C" fn phantom_dock_report(
    dock: *mut Dock,
    key: usize,
    items: *const Bytes,
    count: usize,
) -> f64 {
    let items = read(items, count);
    match dock.as_mut() {
        Some(index) => index.report(key, items),
        None if items.is_empty() => f64::NAN,
        None => Sum::of(items).fraction(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        thread,
    };

    fn sample(token: u64, got: i64) -> Sample {
        Sample {
            token,
            got,
            total: 100,
            known: true,
            fraction: got as f64 / 100.0,
        }
    }

    #[test]
    fn a_tick_delivers_the_latest_from_all_concurrent_workers() {
        let queue = Mutex::new(Transfers::default());
        let tickets: Vec<_> = (0..32).map(|_| queue.lock().unwrap().start()).collect();
        let wakes = AtomicUsize::new(0);
        thread::scope(|scope| {
            for token in tickets {
                let (queue, wakes) = (&queue, &wakes);
                scope.spawn(move || {
                    for n in 1..=100 {
                        if unsafe { phantom_downloads_offer(queue, sample(token, n)) } {
                            wakes.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                });
            }
        });
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
        let mut q = queue.lock().unwrap();
        assert_eq!(q.drain(true, &mut []), usize::MAX);
        let mut out = [Sample::default(); 32];
        assert_eq!(q.drain(true, &mut out), 32);
        out.sort_by_key(|e| e.token);
        for (i, step) in out.iter().enumerate() {
            assert_eq!(*step, sample(i as u64 + 1, 100));
        }
        assert_eq!(q.drain(true, &mut out), 0);
    }

    #[test]
    fn the_last_chunk_before_a_pause_survives_and_repetition_needs_no_timer() {
        let mut q = Transfers::default();
        let id = q.start();
        assert!(q.update(sample(id, 5)));
        assert!(!q.update(sample(id, 21)));
        assert!(!q.update(sample(id, 25)));
        let mut batch = [Sample::default()];
        assert_eq!(q.drain(true, &mut batch), 1);
        assert_eq!(batch[0], sample(id, 25));
        assert!(!q.update(sample(id, 25)));
        assert!(q.update(sample(id, 26)));
        assert_eq!(q.drain(true, &mut batch), 1);
        assert_eq!(batch[0], sample(id, 26));
    }

    #[test]
    fn immediate_flush_and_retry_do_not_duplicate_wakes_or_revive_an_old_job() {
        unsafe {
            let q = phantom_downloads_new();
            let old = phantom_downloads_start(q);
            assert!(phantom_downloads_offer(q, sample(old, 10)));
            let mut result = Sample::default();
            assert_eq!(phantom_downloads_drain(q, false, &mut result, 1), 1);
            assert_eq!(result, sample(old, 10));
            assert!(!phantom_downloads_offer(q, sample(old, 30)));
            phantom_downloads_stop(q, old);
            let new = phantom_downloads_start(q);
            assert_ne!(old, new);
            assert!(!phantom_downloads_offer(q, sample(new, 20)));
            assert!(!phantom_downloads_offer(q, sample(old, 100)));
            assert_eq!(phantom_downloads_drain(q, true, &mut result, 1), 1);
            assert_eq!(result, sample(new, 20));
            assert!(phantom_downloads_offer(q, sample(new, 100)));
            phantom_downloads_stop(q, new);
            assert_eq!(phantom_downloads_drain(q, true, std::ptr::null_mut(), 0), 0);
            assert!(!phantom_downloads_offer(q, sample(old, 99)));
            phantom_downloads_free(q);
        }
    }

    #[test]
    fn dock_replaces_one_window_and_preserves_indeterminate_and_huge_transfers() {
        let mut dock = Dock::default();
        let b = |got, total| Bytes { got, total };
        assert!(dock.report(4, &[]).is_nan());
        assert_eq!(dock.report(1, &[b(6, -1)]), 0.0);
        assert_eq!(dock.report(2, &[b(3, 4), b(1, 1)]), 0.8);
        assert_eq!(dock.report(1, &[b(30, 5)]), 0.9);
        assert_eq!(dock.report(2, &[b(-1, 5)]), 0.5);
        assert_eq!(dock.report(1, &[]), 0.0);
        assert_eq!(
            dock.report(2, &[b(i64::MAX, i64::MAX), b(0, i64::MAX)]),
            0.5
        );
        assert_eq!(dock.report(2, &[b(9999, 10000)]), 0.995);
        assert!(dock.report(2, &[]).is_nan());
    }
}
