//! Pending session rows. Only destination keys and opaque ticket numbers
//! live here. Snapshot values and atomic file operations stay with the host.
use super::{read, write};
use std::collections::{HashMap, VecDeque};

#[repr(C)]
#[derive(Debug, Copy, Clone)]
pub struct Offer {
    ticket: u64,
    schedule: bool,
}

#[repr(C)]
#[derive(Default, Debug, Copy, Clone, PartialEq, Eq)]
pub struct Step {
    ticket: u64,
    first: bool,
}

struct Latest {
    batch: u64,
    index: usize,
    ticket: u64,
}

struct Request {
    ticket: u64,
    previous: Option<usize>,
    newest: bool,
}

struct Batch {
    id: u64,
    requests: Vec<Request>,
}

#[derive(Default)]
pub struct Saves {
    serial: u64,
    open: bool,
    batches: VecDeque<Batch>,
    latest: HashMap<Box<[u8]>, Latest>,
}

impl Saves {
    fn offer(&mut self, key: &[u8], isolated: bool) -> Offer {
        self.serial = self.serial.wrapping_add(1).max(1);
        let ticket = self.serial;
        // A source clear or a blocking write is its own batch. Nothing on
        // either side can supersede a snapshot inside that operation.
        let schedule = isolated || !self.open;
        if schedule {
            self.batches.push_back(Batch {
                id: ticket,
                requests: Vec::new(),
            });
        }
        self.open = !isolated;
        let batch = self.batches.back_mut().unwrap();
        let current = Latest {
            batch: batch.id,
            index: batch.requests.len(),
            ticket,
        };
        let mut previous = None;
        if let Some(entry) = self.latest.get_mut(key) {
            if entry.batch == batch.id {
                previous = Some(entry.index);
                batch.requests[entry.index].newest = false;
            }
            *entry = current;
        } else {
            self.latest.insert(key.into(), current);
        }
        batch.requests.push(Request {
            ticket,
            previous,
            newest: true,
        });
        Offer { ticket, schedule }
    }

    fn pending(&self, key: &[u8]) -> u64 {
        self.latest.get(key).map_or(0, |job| job.ticket)
    }

    fn count(&self) -> usize {
        self.batches.front().map_or(0, |batch| batch.requests.len())
    }

    fn take(&mut self, steps: &mut [Step]) -> usize {
        if steps.len() < self.count() {
            return 0;
        }
        let Some(batch) = self.batches.pop_front() else {
            return 0;
        };
        if self.batches.is_empty() {
            self.open = false;
        }
        // Preserve the order of the last request for every file, including
        // interleaved window and pin saves. Each earlier candidate belongs
        // to exactly one chain. Encoding a newer valid row skips its chain.
        let mut used = 0;
        for (index, request) in batch.requests.iter().enumerate() {
            if !request.newest {
                continue;
            }
            let mut at = Some(index);
            while let Some(slot) = at {
                let candidate = &batch.requests[slot];
                steps[used] = Step {
                    ticket: candidate.ticket,
                    first: slot == index,
                };
                used += 1;
                at = candidate.previous;
            }
        }
        used
    }

    fn finished(&mut self, key: &[u8], ticket: u64) {
        // The previous batch can land while the next is already readable.
        if self.pending(key) == ticket {
            self.latest.remove(key);
        }
    }
}

#[no_mangle]
pub extern "C" fn phantom_saves_new() -> *mut Saves {
    Box::into_raw(Box::<Saves>::default())
}

/// # Safety
/// Consume a live handle returned by phantom_saves_new exactly once.
#[no_mangle]
pub unsafe extern "C" fn phantom_saves_free(handle: *mut Saves) {
    if !handle.is_null() {
        drop(unsafe { Box::from_raw(handle) });
    }
}

/// # Safety
/// Lend the exclusive queue and size readable bytes of a destination key.
#[no_mangle]
pub unsafe extern "C" fn phantom_saves_offer(
    handle: *mut Saves,
    key: *const u8,
    size: usize,
    isolated: bool,
) -> Offer {
    unsafe { (&mut *handle).offer(read(key, size), isolated) }
}

/// # Safety
/// Lend a live queue and size readable bytes of a destination key.
#[no_mangle]
pub unsafe extern "C" fn phantom_saves_pending(
    handle: *const Saves,
    key: *const u8,
    size: usize,
) -> u64 {
    unsafe { (&*handle).pending(read(key, size)) }
}

/// # Safety
/// Lend the exclusive queue before inserting a serial queue barrier.
#[no_mangle]
pub unsafe extern "C" fn phantom_saves_seal(handle: *mut Saves) {
    unsafe { (*handle).open = false };
}

/// # Safety
/// Lend a live queue without simultaneous mutation.
#[no_mangle]
pub unsafe extern "C" fn phantom_saves_count(handle: *const Saves) -> usize {
    unsafe { (&*handle).count() }
}

/// # Safety
/// Lend the exclusive queue and a disjoint capacity-element writable array.
#[no_mangle]
pub unsafe extern "C" fn phantom_saves_take(
    handle: *mut Saves,
    steps: *mut Step,
    capacity: usize,
) -> usize {
    unsafe { (&mut *handle).take(write(steps, capacity)) }
}

/// # Safety
/// Lend the exclusive queue and size readable bytes of a destination key.
#[no_mangle]
pub unsafe extern "C" fn phantom_saves_finished(
    handle: *mut Saves,
    key: *const u8,
    size: usize,
    ticket: u64,
) {
    unsafe { (&mut *handle).finished(read(key, size), ticket) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain(queue: &mut Saves) -> Vec<(u64, bool)> {
        let mut out = vec![Step::default(); queue.count()];
        assert_eq!(queue.take(&mut out), out.len());
        out.iter().map(|s| (s.ticket, s.first)).collect()
    }

    #[test]
    fn one_schedule_for_a_burst_with_newest_first_fallbacks_per_destination() {
        let mut queue = Saves::default();
        assert!(queue.offer(b"window", false).schedule);
        assert!(!queue.offer(b"pins", false).schedule);
        assert!(!queue.offer(b"window", false).schedule);
        assert!(!queue.offer(b"other", false).schedule);
        assert!(!queue.offer(b"pins", false).schedule);
        assert_eq!(queue.pending(b"window"), 3);
        assert_eq!(queue.pending(b"pins"), 5);
        assert_eq!(
            drain(&mut queue),
            [(3, true), (1, false), (4, true), (5, true), (2, false),]
        );
        assert!(queue.offer(b"window", false).schedule);
    }

    #[test]
    fn previous_completion_cannot_retire_a_newer_inflight_row() {
        let mut queue = Saves::default();
        let old = queue.offer(b"home", false);
        drain(&mut queue);
        let new = queue.offer(b"home", false);
        queue.finished(b"home", old.ticket);
        assert_eq!(queue.pending(b"home"), new.ticket);
        assert_eq!(drain(&mut queue), [(new.ticket, true)]);
        queue.finished(b"home", new.ticket);
        assert_eq!(queue.pending(b"home"), 0);
        assert!(queue.latest.is_empty());
    }

    #[test]
    fn recovery_blocking_writes_and_fences_cut_both_sides() {
        let mut queue = Saves::default();
        assert!(queue.offer(b"source", false).schedule);
        assert!(queue.offer(b"target", true).schedule);
        assert!(queue.offer(b"source", false).schedule);
        queue.open = false;
        assert!(queue.offer(b"source", false).schedule);
        assert_eq!(drain(&mut queue), [(1, true)]);
        assert_eq!(drain(&mut queue), [(2, true)]);
        assert_eq!(drain(&mut queue), [(3, true)]);
        assert!(!queue.offer(b"source", false).schedule);
        assert_eq!(drain(&mut queue), [(5, true), (4, false)]);
        assert_eq!(queue.count(), 0);
    }

    #[test]
    fn a_short_output_never_discards_a_batch_or_a_pending_read() {
        let mut queue = Saves::default();
        for _ in 0..300 {
            queue.offer(b"session", false);
        }
        assert_eq!(queue.take(&mut [Step::default(); 2]), 0);
        assert_eq!(queue.pending(b"session"), 300);
        let steps = drain(&mut queue);
        assert_eq!(steps.len(), 300);
        assert_eq!(steps.iter().filter(|(_, first)| *first).count(), 1);
        assert_eq!(steps[299], (1, false));
    }
}
