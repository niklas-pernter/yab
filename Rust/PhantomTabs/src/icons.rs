//! Cold icon requests share a bounded FIFO. Only normalized public site
//! keys cross the boundary. URLs and image objects stay in the host.
use super::{read, write};
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;

#[derive(Default)]
pub struct Queue {
    pending: HashSet<Rc<[u8]>>,
    order: VecDeque<(Rc<[u8]>, usize)>,
    free: Vec<usize>,
    active: usize,
    limit: usize,
}

impl Queue {
    fn offer(&mut self, site: &[u8]) -> Option<usize> {
        if site.is_empty() || self.pending.contains(site) {
            return None;
        }
        // The host appends only when all earlier slots are occupied.
        let slot = self.free.pop().unwrap_or(self.order.len());
        let site = Rc::<[u8]>::from(site);
        self.pending.insert(site.clone());
        self.order.push_back((site, slot));
        Some(slot)
    }

    fn take(&mut self) -> Option<usize> {
        if self.active >= self.limit {
            return None;
        }
        let (site, slot) = self.order.pop_front()?;
        self.pending.remove(&site);
        // The host takes ownership of this payload and rechecks its cache
        // and any live-page request before starting a network task.
        self.free.push(slot);
        self.active += 1;
        Some(slot)
    }

    fn finished(&mut self) {
        self.active = self.active.saturating_sub(1);
    }
}

#[no_mangle]
pub extern "C" fn phantom_icon_queue(limit: usize) -> *mut Queue {
    Box::into_raw(Box::new(Queue {
        limit,
        ..Default::default()
    }))
}

/// # Safety
/// Release an owned queue once, after all other calls have finished.
#[no_mangle]
pub unsafe extern "C" fn phantom_icon_queue_free(queue: *mut Queue) {
    if !queue.is_null() {
        drop(unsafe { Box::from_raw(queue) });
    }
}

/// # Safety
/// Exclusively borrow the queue and a readable site key. A nonnegative
/// result reserves a payload slot until the corresponding take.
#[no_mangle]
pub unsafe extern "C" fn phantom_icon_offer(
    queue: *mut Queue,
    site: *const u8,
    bytes: usize,
) -> isize {
    unsafe { &mut *queue }
        .offer(unsafe { read(site, bytes) })
        .map_or(-1, |slot| slot as isize)
}

/// # Safety
/// Exclusively borrow a queue. Finish each returned slot once, including
/// those the host skips due to an import or live request while waiting.
#[no_mangle]
pub unsafe extern "C" fn phantom_icon_take(queue: *mut Queue) -> isize {
    unsafe { &mut *queue }
        .take()
        .map_or(-1, |slot| slot as isize)
}

/// # Safety
/// Exclusively borrow the live queue on its owning thread.
#[no_mangle]
pub unsafe extern "C" fn phantom_icon_finished(queue: *mut Queue) {
    unsafe { &mut *queue }.finished();
}

// Each cache assigns a unique, increasing use number starting at one.
// Select the last use to evict without sorting strings or retaining images.
fn cutoff(uses: &mut [u64], limit: usize) -> u64 {
    if uses.len() <= limit {
        return 0;
    }
    let keep = limit / 10 * 9 + limit % 10 * 9 / 10;
    let position = uses.len() - keep - 1;
    *uses.select_nth_unstable(position).1
}

/// # Safety
/// Lend count exclusive use numbers. Their order is scratch space.
#[no_mangle]
pub unsafe extern "C" fn phantom_icon_cutoff(uses: *mut u64, count: usize, limit: usize) -> u64 {
    cutoff(unsafe { write(uses, count) }, limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_keep_order_and_recycle_slots_behind_live_requests() {
        let mut queue = Queue {
            limit: 4,
            ..Default::default()
        };
        for i in 0..2048 {
            let host = format!("site-{i}.test");
            assert_eq!(queue.offer(host.as_bytes()), Some(i));
            assert_eq!(queue.offer(host.as_bytes()), None);
        }
        for i in 0..4 {
            assert_eq!(queue.take(), Some(i));
        }
        assert_eq!(queue.take(), None);
        assert_eq!(queue.offer(b"site-2047.test"), None);
        // Once taken, a host is guarded by the native busy set. A later
        // explicit refresh can then queue a new request behind all others.
        queue.finished();
        assert_eq!(queue.offer(b"site-0.test"), Some(3));
        for i in 4..2048 {
            assert_eq!(queue.take(), Some(i));
            assert_eq!(queue.take(), None);
            queue.finished();
        }
        assert_eq!(queue.take(), Some(3));
        assert!(queue.pending.is_empty());
        assert_eq!(queue.take(), None);
    }

    #[test]
    fn cutoff_matches_oldest_first_trim() {
        for limit in [0, 1, 9, 10, 11, 999, 1000] {
            let mut uses: Vec<_> = (0..=limit as u64).map(|i| i * 17 + 1).rev().collect();
            assert_eq!(cutoff(&mut uses[..limit], limit), 0);
            let oldest = cutoff(&mut uses, limit);
            assert_eq!(uses.iter().filter(|&&v| v > oldest).count(), limit * 9 / 10);
            assert_eq!(oldest, (limit - limit * 9 / 10) as u64 * 17 + 1);
        }
    }
}
