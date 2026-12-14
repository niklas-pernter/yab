//! Input buffers are borrowed for a single synchronous call.
use super::{read, write};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Line {
    start: usize,
    length: usize,
    badfilter: bool,
    skip: bool,
}

fn blank(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r')
}

/// Scan list input in bounded chunks, without allocating a string per
/// comment. Keep the original lines and order for the WebKit rule parser.
/// # Safety
/// bytes covers size bytes. lines covers capacity initialized records.
/// cursor points to an initialized offset. All three buffers are disjoint.
#[no_mangle]
pub unsafe extern "C" fn phantom_filters(
    bytes: *const u8,
    size: usize,
    lines: *mut Line,
    capacity: usize,
    cursor: *mut usize,
) -> usize {
    let data = unsafe { read(bytes, size) };
    let out = unsafe { write(lines, capacity) };
    let at = unsafe { &mut *cursor };
    let mut count = 0;
    while *at < size && count < capacity {
        let mut start = *at;
        let mut end = start;
        while end < size && data[end] != b'\n' {
            end += 1;
        }
        *at = (end + 1).min(size);
        while start < end && blank(data[start]) {
            start += 1;
        }
        while end > start && blank(data[end - 1]) {
            end -= 1;
        }
        if start == end || matches!(data[start], b'!' | b'[') {
            continue;
        }
        let line = &data[start..end];
        out[count] = Line {
            start,
            length: line.len(),
            badfilter: line.windows(9).any(|w| w == b"badfilter"),
            skip: line.windows(8).any(|w| w == b"urlskip="),
        };
        count += 1;
    }
    count
}

#[repr(C)]
#[derive(Default)]
pub struct Meter {
    last: f64,
    received: i64,
    total: i64,
    started: bool,
}

/// # Safety
/// The caller holds the transfer lock and lends one initialized meter.
#[no_mangle]
pub unsafe extern "C" fn phantom_progress(
    meter: *mut Meter,
    now: f64,
    interval: f64,
    received: i64,
    total: i64,
) -> bool {
    let m = unsafe { &mut *meter };
    if m.started {
        if received == m.received && total == m.total {
            return false;
        }
        let complete = total > 0 && received >= total;
        let restarted = received < m.received || total != m.total;
        if !complete && !restarted && now >= m.last && now - m.last < interval {
            return false;
        }
    }
    *m = Meter {
        last: now,
        received,
        total,
        started: true,
    };
    true
}

/// Count only isolated crashes. Retaining the most recent limit events
/// gives the same rolling threshold even through repeated manual retries.
/// # Safety
/// The caller lends count initialized times, including the current event.
#[no_mangle]
pub unsafe extern "C" fn phantom_crashes(
    times: *mut f64,
    count: usize,
    now: f64,
    window: f64,
    limit: usize,
) -> usize {
    let times = unsafe { write(times, count) };
    let recent = super::compact(times, |t| now - *t < window);
    let start = recent.len().saturating_sub(limit);
    recent.copy_within(start.., 0);
    recent.len() - start
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Sample {
    time: f64,
    cpu: f64,
}

/// Keep the last CPU sample before the window. A reset of the process
/// counter begins a new window, never a decision about an earlier process.
/// # Safety
/// samples covers count initialized readings. discard is a separate writable word.
#[no_mangle]
pub unsafe extern "C" fn phantom_overloaded(
    samples: *const Sample,
    count: usize,
    window: f64,
    share: f64,
    discard: *mut usize,
) -> bool {
    let samples = unsafe { read(samples, count) };
    let drop = unsafe { &mut *discard };
    *drop = 0;
    let Some(last) = samples.last() else {
        return false;
    };
    for (i, w) in samples.windows(2).enumerate() {
        if w[1].cpu < w[0].cpu
            || w[1].time < w[0].time
            || (i + 2 < count && last.time - w[1].time >= window)
        {
            *drop = i + 1;
        }
    }
    let first = samples[*drop];
    let span = last.time - first.time;
    span > 0.0 && span >= window * 0.95 && (last.cpu - first.cpu) / span >= share
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_filter_chunks_keep_offsets_and_precedence() {
        let data = " \r\n!comment\n[header]\n \t||a^$badfilter\r\n\té$urlskip=x ";
        let mut line = Line::default();
        let mut at = 0;
        for (expected, bad, skip) in [
            ("||a^$badfilter", true, false),
            ("é$urlskip=x", false, true),
        ] {
            let n = unsafe { phantom_filters(data.as_ptr(), data.len(), &mut line, 1, &mut at) };
            assert_eq!(n, 1);
            assert_eq!(&data[line.start..line.start + line.length], expected);
            assert_eq!((line.badfilter, line.skip), (bad, skip));
        }
        assert_eq!(at, data.len());
    }

    #[test]
    fn unknown_sizes_resume_completion_and_duplicate_progress() {
        let mut meter = Meter::default();
        let mut pass = |t, n, total| unsafe { phantom_progress(&mut meter, t, 0.25, n, total) };
        assert!(pass(0., 0, -1));
        assert!(!pass(0.2, 1, -1));
        assert!(pass(0.25, 2, -1));
        assert!(pass(0.26, 2, 10));
        assert!(!pass(0.27, 3, 10));
        assert!(pass(0.28, 10, 10));
        assert!(!pass(1.0, 10, 10));
        assert!(pass(1.01, 0, 10));
    }

    #[test]
    fn rolling_crash_history_is_bounded_even_after_many_retries() {
        let mut history = Vec::new();
        for i in 0..5000 {
            let now = i as f64;
            history.push(now);
            let n = unsafe { phantom_crashes(history.as_mut_ptr(), history.len(), now, 60., 3) };
            history.truncate(n);
            assert_eq!(n, (i + 1).min(3));
        }
        assert_eq!(history, [4997., 4998., 4999.]);
        history.push(5059.);
        assert_eq!(
            unsafe { phantom_crashes(history.as_mut_ptr(), history.len(), 5059., 60., 3) },
            1
        );
    }

    #[test]
    fn reset_cpu_reading_starts_a_new_window() {
        let mut data = [
            Sample { time: 0., cpu: 10. },
            Sample { time: 8., cpu: 14. },
            Sample {
                time: 18.,
                cpu: 18.,
            },
        ];
        let mut discard = 0;
        assert!(unsafe { phantom_overloaded(data.as_ptr(), 3, 10., 0.25, &mut discard) });
        assert_eq!(discard, 1);
        data[2].cpu = 0.;
        assert!(!unsafe { phantom_overloaded(data.as_ptr(), 3, 10., 0.25, &mut discard) });
        assert_eq!(discard, 2);
    }
}
