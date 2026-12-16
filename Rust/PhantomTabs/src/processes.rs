//! Browser process accounting. Only snapshot IDs, counts and byte values
//! enter this module. Process access and WebKit eligibility stay on the Mac.
use super::{compact, read, write};
use std::collections::HashMap;

#[no_mangle]
pub extern "C" fn phantom_process_limit(memory: u64) -> usize {
    (memory / 2 / (85 << 20)).clamp(3, 82) as usize
}

#[repr(C)]
pub struct ProcessBudget {
    page: u64,
    worker: u64,
}

#[no_mangle]
pub extern "C" fn phantom_process_budget(
    memory: u64,
    heavy_mb: f64,
    roomy_mb: f64,
    worker_mb: f64,
    pressure: isize,
) -> ProcessBudget {
    let limit = |mb: f64, fallback| {
        if mb.is_finite() && mb > 0.0 {
            (mb as u64).saturating_mul(1 << 20)
        } else {
            fallback
        }
    };
    let small = memory <= 8 << 30;
    let heavy = limit(heavy_mb, if small { 1 << 30 } else { 1536 << 20 });
    ProcessBudget {
        page: if pressure >= 2 {
            heavy
        } else {
            limit(roomy_mb, heavy.max(memory / 4))
        },
        worker: limit(worker_mb, if small { 1536 << 20 } else { 2 << 30 }),
    }
}

fn candidates(loads: &[usize], limit: usize, order: &mut [usize]) -> usize {
    // WebKit's spares count toward the threshold but cannot supply a view.
    if loads.len() < limit {
        return 0;
    }
    let mut count = 0;
    let mut sorted = true;
    let mut previous = 0;
    for (slot, &load) in loads.iter().enumerate() {
        if load != 0 {
            order[count] = slot;
            count += 1;
            sorted &= load >= previous;
            previous = load;
        }
    }
    if !sorted {
        order[..count].sort_unstable_by_key(|&slot| (loads[slot], slot));
    }
    count
}

/// # Safety
/// Lend count load values and a separate output buffer of count slots.
#[no_mangle]
pub unsafe extern "C" fn phantom_process_order(
    loads: *const usize,
    count: usize,
    limit: usize,
    order: *mut usize,
) -> usize {
    candidates(unsafe { read(loads, count) }, limit, unsafe {
        write(order, count)
    })
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ProcessPage {
    slot: usize,
    pid: i32,
    worker: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct ProcessGroup {
    start: usize,
    count: usize,
    pid: i32,
    worker: bool,
}

fn group(
    pages: &[ProcessPage],
    workers_only: bool,
    groups: &mut [ProcessGroup],
    slots: &mut [usize],
) -> usize {
    // Prefix sums pack the groups into a single caller-owned slot buffer.
    // The first page fixes the group's order. Any worker admits the entire
    // group so that checks still see every page that would be affected.
    let mut by_pid = HashMap::with_capacity(pages.len());
    let mut count = 0;
    for page in pages {
        let at = *by_pid.entry(page.pid).or_insert_with(|| {
            let at = count;
            count += 1;
            groups[at] = ProcessGroup {
                pid: page.pid,
                ..Default::default()
            };
            at
        });
        groups[at].count += 1;
        groups[at].worker |= page.worker;
    }
    let groups = &mut groups[..count];
    let mut offset = 0;
    for group in groups.iter_mut() {
        group.start = offset;
        if !workers_only || group.worker {
            offset += group.count;
        }
        group.count = 0;
    }
    for page in pages {
        let group = &mut groups[by_pid[&page.pid]];
        if !workers_only || group.worker {
            slots[group.start + group.count] = page.slot;
            group.count += 1;
        }
    }
    if workers_only {
        compact(groups, |group| group.worker).len()
    } else {
        count
    }
}

/// # Safety
/// Lend count page records and two disjoint, writable buffers of count elements.
#[no_mangle]
pub unsafe extern "C" fn phantom_process_groups(
    pages: *const ProcessPage,
    count: usize,
    workers_only: bool,
    groups: *mut ProcessGroup,
    slots: *mut usize,
) -> usize {
    group(
        unsafe { read(pages, count) },
        workers_only,
        unsafe { write(groups, count) },
        unsafe { write(slots, count) },
    )
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ProcessMemory {
    bytes: u64,
    share: u64,
    views: usize,
    measured: bool,
    known: bool,
}

#[repr(C)]
pub struct ProcessTotals {
    bytes: u64,
    views: usize,
    complete: bool,
}

fn memory(samples: &mut [ProcessMemory]) -> ProcessTotals {
    let mut totals = ProcessTotals {
        bytes: 0,
        views: 0,
        complete: true,
    };
    for sample in samples {
        // Unknown view ownership invalidates all sleep estimates. A missing
        // footprint, by contrast, invalidates only that process's estimate.
        totals.complete &= sample.known;
        if sample.measured {
            totals.bytes = totals.bytes.saturating_add(sample.bytes);
        }
        sample.share = if sample.known && sample.measured && sample.views > 0 {
            totals.views = totals.views.saturating_add(sample.views);
            sample.bytes / sample.views as u64
        } else {
            0
        };
    }
    totals
}

/// # Safety
/// Lend count writable memory samples. The host applies shares only to
/// measured processes and only if the complete flag is true.
#[no_mangle]
pub unsafe extern "C" fn phantom_process_memory(
    samples: *mut ProcessMemory,
    count: usize,
) -> ProcessTotals {
    memory(unsafe { write(samples, count) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_track_small_machines_pressure_and_overrides() {
        assert_eq!(phantom_process_limit(0), 3);
        assert_eq!(phantom_process_limit(8 << 30), 48);
        assert_eq!(phantom_process_limit(u64::MAX), 82);
        let small = phantom_process_budget(8 << 30, 0., 0., 0., 2);
        assert_eq!(small.page, 1 << 30);
        assert_eq!(small.worker, 1536 << 20);
        let large = phantom_process_budget(16 << 30, 0., 0., 0., 1);
        assert_eq!(large.page, 4 << 30);
        assert_eq!(large.worker, 2 << 30);
        let custom = |level| phantom_process_budget(8 << 30, 19., 17., 16., level);
        assert_eq!(custom(1).page, 17 << 20);
        assert_eq!(custom(4).page, 19 << 20);
        assert_eq!(custom(4).worker, 16 << 20);
        let raised = phantom_process_budget(8 << 30, 4096., 0., 0., 1);
        assert_eq!(raised.page, 4096 << 20);
    }

    #[test]
    fn spares_count_towards_sharing_and_equal_loads_keep_order() {
        let loads = [3, 1, 0, 2, 1, 3];
        let mut order = [0; 6];
        assert_eq!(candidates(&loads, 7, &mut order), 0);
        assert_eq!(candidates(&loads, 6, &mut order), 5);
        assert_eq!(order[..5], [1, 4, 3, 0, 5]);
        assert_eq!(candidates(&[0, 1, 1, 0, 1], 1, &mut order), 3);
        assert_eq!(order[..3], [1, 2, 4]);
    }

    #[test]
    fn worker_filter_includes_unrelated_siblings_in_original_order() {
        let pages = [1, 2, 1, 3, 2, 4, 3].map(|pid| ProcessPage {
            pid,
            slot: 0,
            worker: false,
        });
        let mut pages = pages;
        for (i, page) in pages.iter_mut().enumerate() {
            page.slot = i * 2;
            page.worker = matches!(i, 4 | 6);
        }
        let mut groups = [ProcessGroup::default(); 7];
        let mut slots = [0; 7];
        assert_eq!(group(&pages, false, &mut groups, &mut slots), 4);
        assert_eq!(slots, [0, 4, 2, 8, 6, 12, 10]);
        assert_eq!(group(&pages, true, &mut groups, &mut slots), 2);
        assert_eq!(
            groups[0],
            ProcessGroup {
                pid: 2,
                start: 0,
                count: 2,
                worker: true
            }
        );
        assert_eq!(
            groups[1],
            ProcessGroup {
                pid: 3,
                start: 2,
                count: 2,
                worker: true
            }
        );
        assert_eq!(slots[..4], [2, 8, 6, 12]);
    }

    #[test]
    fn unknown_views_and_missing_footprints_are_distinct() {
        let measured = |bytes, views| ProcessMemory {
            bytes,
            views,
            measured: true,
            known: true,
            share: 0,
        };
        let mut samples = [
            measured(101, 2),
            measured(19, 0),
            measured(0, 1),
            ProcessMemory {
                measured: false,
                ..measured(50, 8)
            },
        ];
        let totals = memory(&mut samples);
        assert!(totals.complete);
        assert_eq!(totals.bytes, 120);
        assert_eq!(totals.views, 3);
        assert_eq!(samples.map(|m| m.share), [50, 0, 0, 0]);
        samples[0].known = false;
        assert!(!memory(&mut samples).complete);
        assert_eq!(samples[0].share, 0);
        assert_eq!(
            memory(&mut [measured(u64::MAX, 1), measured(1, 1)]).bytes,
            u64::MAX
        );
    }
}
