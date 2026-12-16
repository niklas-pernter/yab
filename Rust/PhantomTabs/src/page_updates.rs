//! Presentation work following navigation, dynamic site changes and scrolling.
//! No URL, host, page handle or pixel buffer survives a call.
use crate::read;

const WAKE: u8 = 0;
const WEBKIT: u8 = 1;
const CHROMIUM: u8 = 2;
const SCROLL: u8 = 3;
const CONFIRM: u8 = 4;
const SUPERSEDE: u8 = 5;

#[repr(C)]
#[derive(Default)]
pub struct State {
    arrived: f64,
    still: f64,
    last_scroll: f64,
    scroll_check: f64,
    confirmation: f64,
    step: u8,
    chromium: bool,
}

#[repr(C)]
pub struct Update {
    deadline: f64,
    arrival: bool,
    scroll: bool,
    confirm: bool,
}

impl State {
    fn next_arrival(&self) -> f64 {
        let offsets: &[f64] = if self.chromium {
            &[1.0, 3.5]
        } else {
            &[0.4, 1.0, 2.0, 3.5]
        };
        self.step
            .checked_sub(1)
            .and_then(|i| offsets.get(usize::from(i)))
            .map_or(f64::INFINITY, |offset| self.arrived + offset)
    }

    fn update(&mut self, event: u8, now: f64) -> Update {
        let mut next = Update {
            deadline: f64::INFINITY,
            arrival: false,
            scroll: false,
            confirm: false,
        };
        match event {
            WEBKIT | CHROMIUM => {
                self.arrived = now;
                self.chromium = event == CHROMIUM;
                self.step = 1;
            }
            SCROLL => {
                self.still = now + 0.15;
                // Do not rearm the host timer on every scroll message.
                if self.scroll_check == 0.0 {
                    self.scroll_check = self.still;
                }
            }
            CONFIRM => self.confirmation = now + 0.18,
            SUPERSEDE => self.confirmation = 0.0,
            WAKE if now.is_finite() => {
                // A busy main thread can miss several deadlines. One fresh
                // read covers them, including a coincident scroll sample.
                while self.next_arrival() <= now {
                    next.arrival = true;
                    self.step += 1;
                }
                if self.scroll_check != 0.0 && now >= self.scroll_check {
                    let due = self.still.min(self.last_scroll + 1.0);
                    if now < due - 0.01 {
                        self.scroll_check = due.max(now + 0.02);
                    } else {
                        self.scroll_check = 0.0;
                        self.last_scroll = now;
                        next.scroll = true;
                    }
                }
                if self.confirmation != 0.0 && now >= self.confirmation {
                    next.confirm = true;
                    self.confirmation = 0.0;
                }
            }
            _ => {}
        }
        next.deadline = self.next_arrival();
        for other in [self.scroll_check, self.confirmation] {
            if other > 0.0 {
                next.deadline = next.deadline.min(other);
            }
        }
        next
    }
}

/// # Safety
/// Pass a unique live clock and monotonic media time in seconds.
#[no_mangle]
pub unsafe extern "C" fn phantom_page_update(state: *mut State, event: u8, now: f64) -> Update {
    unsafe { &mut *state }.update(event, now)
}

fn lightness(bytes: &[u8]) -> f64 {
    let mut sum = 0_u64;
    let mut cover = 0_u64;
    for rgba in bytes.chunks_exact(4) {
        sum += 299 * u64::from(rgba[0]) + 587 * u64::from(rgba[1]) + 114 * u64::from(rgba[2]);
        cover += u64::from(rgba[3]);
    }
    if cover == 0 || 2 * cover < (bytes.len() / 4) as u64 * 255 {
        return f64::NAN;
    }
    sum as f64 / (cover * 1000) as f64
}

/// # Safety
/// Borrow bytes of initialized premultiplied sRGB RGBA for this call.
#[no_mangle]
pub unsafe extern "C" fn phantom_page_lightness(rgba: *const u8, bytes: usize) -> f64 {
    if !bytes.is_multiple_of(4) || rgba.is_null() {
        return f64::NAN;
    }
    lightness(unsafe { read(rgba, bytes) })
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Color {
    red: f64,
    green: f64,
    blue: f64,
    valid: bool,
}

impl Color {
    fn near(self, other: Self) -> bool {
        const DISTANCE: f64 = 12.0 / 255.0;
        (self.red - other.red).abs() <= DISTANCE
            && (self.green - other.green).abs() <= DISTANCE
            && (self.blue - other.blue).abs() <= DISTANCE
    }
}

fn tone(bytes: &[u8], width: usize, height: usize) -> Option<Color> {
    const ACROSS: usize = 48;
    const ROWS: usize = 3;
    if width == 0 || height == 0 || width.checked_mul(height)?.checked_mul(4)? != bytes.len() {
        return None;
    }
    let rows = height.min(ROWS);
    let needed = (rows * ACROSS * 7).div_ceil(10);
    let mut samples = [Color::default(); ROWS * ACROSS];
    let mut n = 0;
    let middle = |slot: usize, count: usize, extent: usize| {
        (((slot as f64 + 0.5) / count as f64 * extent as f64) as usize).min(extent - 1)
    };
    for y in 0..rows {
        let py = middle(y, rows, height);
        for x in 0..ACROSS {
            let px = middle(x, ACROSS, width);
            let i = (py * width + px) * 4;
            let alpha = f64::from(bytes[i + 3]) / 255.0;
            if alpha < 0.98 {
                continue;
            }
            samples[n] = Color {
                red: f64::from(bytes[i]) / 255.0 / alpha,
                green: f64::from(bytes[i + 1]) / 255.0 / alpha,
                blue: f64::from(bytes[i + 2]) / 255.0 / alpha,
                valid: true,
            };
            n += 1;
        }
    }
    if n < needed {
        return None;
    }

    // Every sample, including repeated colors, has a vote. The earliest
    // seed wins ties. Stop counting once even a perfect suffix cannot win.
    let samples = &samples[..n];
    let mut best = needed - 1;
    let mut winner = None;
    for &seed in samples {
        let mut matched = 0;
        for (i, &candidate) in samples.iter().enumerate() {
            matched += usize::from(seed.near(candidate));
            if matched + (n - i - 1) <= best {
                break;
            }
        }
        if matched > best {
            best = matched;
            winner = Some(seed);
            if best == n {
                break;
            }
        }
    }
    let seed = winner?;
    let mut sum = Color::default();
    for &sample in samples {
        if seed.near(sample) {
            sum.red += sample.red;
            sum.green += sample.green;
            sum.blue += sample.blue;
        }
    }
    Some(Color {
        red: sum.red / best as f64,
        green: sum.green / best as f64,
        blue: sum.blue / best as f64,
        valid: true,
    })
}

/// # Safety
/// Lend exactly width times height contiguous sRGB RGBA pixels.
#[no_mangle]
pub unsafe extern "C" fn phantom_page_tone(
    rgba: *const u8,
    bytes: usize,
    width: usize,
    height: usize,
) -> Color {
    if rgba.is_null() {
        return Color::default();
    }
    tone(unsafe { read(rgba, bytes) }, width, height).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_burst_replaces_pending_reads_and_missed_checks_collapse() {
        let mut state = State::default();
        for i in 0..100 {
            let now = 10.0 + f64::from(i) / 100.0;
            let plan = state.update(WEBKIT, now);
            assert_eq!(plan.deadline, now + 0.4);
            assert!(!plan.arrival);
        }
        let early = state.update(WAKE, 11.0);
        assert!(!early.arrival);
        let busy = state.update(WAKE, 13.1);
        assert!(busy.arrival && !busy.scroll);
        assert!((busy.deadline - 14.49).abs() < 1e-10);
        let last = state.update(WAKE, busy.deadline);
        assert!(last.arrival && last.deadline.is_infinite());
        assert_eq!(state.update(CHROMIUM, 20.0).deadline, 21.0);
        assert_eq!(state.update(WAKE, 21.0).deadline, 23.5);
    }

    #[test]
    fn a_long_scroll_defers_without_rescheduling_each_frame() {
        let mut state = State::default();
        let first = state.update(SCROLL, 20.0);
        for i in 1..10 {
            assert_eq!(
                state.update(SCROLL, 20.0 + f64::from(i) / 100.0).deadline,
                first.deadline
            );
        }
        let read = state.update(WAKE, first.deadline);
        assert!(read.scroll && !read.arrival && !read.confirm);
        for i in 1..=103 {
            let now = first.deadline + f64::from(i) / 100.0;
            let next = state.update(SCROLL, now);
            if next.deadline <= now && state.update(WAKE, now).scroll {
                assert!((now - first.deadline - 1.0).abs() < 0.03);
                return;
            }
        }
        panic!("continuous scroll never sampled");
    }

    #[test]
    fn color_confirmation_never_steals_an_arrival_or_replays_an_old_read() {
        let mut state = State::default();
        let original = state.update(WEBKIT, 1.0);
        let old = state.update(CONFIRM, 1.01);
        assert!(old.deadline < original.deadline);
        assert_eq!(state.update(SUPERSEDE, 1.02).deadline, original.deadline);
        assert!(!state.update(WAKE, old.deadline).confirm);
        state.update(CONFIRM, 1.21);
        state.update(SCROLL, 1.25);
        let read = state.update(WAKE, 1.41);
        assert!(read.arrival && read.scroll && read.confirm);
        assert_eq!(read.deadline, 2.0);
    }

    #[test]
    fn coverage_normalizes_premultiplied_channels() {
        assert_eq!(lightness(&[255, 0, 0, 255, 0, 0, 0, 0]), 0.299);
        assert!(lightness(&[127, 127, 127, 127]).is_nan());
        assert!(lightness(&[]).is_nan());
        let color = tone(&[125, 0, 250, 250], 1, 1).unwrap();
        assert_eq!(color.red, 0.5);
        assert_eq!(color.blue, 1.0);
        assert!(tone(&[125, 0, 249, 249], 1, 1).is_none());
        assert!(tone(&[0; 4], usize::MAX, 1).is_none());
    }

    #[test]
    fn clustered_colors_need_seventy_percent_of_all_sample_points() {
        let mut row = [0; 48 * 4];
        for (i, rgba) in row.chunks_exact_mut(4).enumerate() {
            let v = if i < 33 { 90 } else { 190 };
            rgba.copy_from_slice(&[v, v, v, 255]);
        }
        assert!(tone(&row, 48, 1).is_none());
        row[33 * 4..34 * 4].copy_from_slice(&[100, 100, 100, 255]);
        let result = tone(&row, 48, 1).unwrap();
        let expected = (90.0 * 33.0 + 100.0) / 34.0 / 255.0;
        assert!((result.red - expected).abs() < 1e-10);
    }
}
