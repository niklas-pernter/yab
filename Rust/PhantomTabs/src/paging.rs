//! Column and workspace gestures use points, seconds and signed row deltas.
//! Positive steps move forward while the row itself travels left.
use crate::read;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Rules {
    follow: f64,
    give: f64,
    still: f64,
    recent: f64,
    response: f64,
    damping: f64,
    notches: f64,
    points: f64,
    gather: f64,
    quiet: f64,
    hold: f64,
}

const RULES: Rules = Rules {
    follow: 0.5,
    give: 0.15,
    still: 5.0,
    recent: 0.06,
    response: 0.2,
    damping: 1.0,
    notches: 2.0,
    points: 10.0,
    gather: 0.065,
    quiet: 0.2,
    hold: 0.25,
};

#[no_mangle]
pub extern "C" fn phantom_paging_rules() -> Rules {
    RULES
}

#[repr(C)]
pub struct Follow {
    offset: f64,
    opacity: f64,
    toward: isize,
    build: bool,
}

fn rubber(past: f64, page: f64) -> f64 {
    if past > 0.0 && page > 0.0 {
        (1.0 - 1.0 / (past * RULES.give / page + 1.0)) * page
    } else {
        0.0
    }
}

#[no_mangle]
pub extern "C" fn phantom_paging_follow(
    travel: f64,
    page: f64,
    back: bool,
    forward: bool,
) -> Follow {
    let raw = travel * RULES.follow;
    let low = if forward { -page } else { 0.0 };
    let high = if back { page } else { 0.0 };
    let offset = if raw < low {
        low - rubber(low - raw, page)
    } else if raw > high {
        high + rubber(raw - high, page)
    } else {
        raw
    };
    Follow {
        offset,
        opacity: (offset.abs() / page.max(1.0)).min(1.0),
        toward: if offset < 0.0 { 1 } else { -1 },
        build: (offset < 0.0 && forward) || (offset > 0.0 && back),
    }
}

#[repr(C)]
pub struct Release {
    step: isize,
    target: f64,
    velocity: f64,
    pace: f64,
}

#[no_mangle]
pub extern "C" fn phantom_paging_release(
    offset: f64,
    speed: f64,
    page: f64,
    back: bool,
    forward: bool,
) -> Release {
    let along = if page > 0.0 { -offset / page } else { 0.0 };
    let step = if speed.abs() >= RULES.still {
        if speed < 0.0 {
            along.ceil() as isize
        } else {
            along.floor() as isize
        }
    } else if along.abs() > 0.5 {
        if along > 0.0 {
            1
        } else {
            -1
        }
    } else {
        0
    }
    .clamp(-isize::from(back), isize::from(forward));
    let velocity = speed * RULES.follow;
    let target = -(step as f64) * page;
    let delta = offset - target;
    Release {
        step,
        target,
        velocity,
        pace: if delta.abs() > 0.25 {
            -velocity / delta
        } else {
            0.0
        },
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Sample {
    time: f64,
    delta: f64,
}

fn speed(moves: &[Sample], lifted: f64) -> f64 {
    let mut recent = moves.iter().filter(|m| lifted - m.time <= RULES.recent);
    let Some(first) = recent.next() else {
        return 0.0;
    };
    let mut last = first;
    let mut moved = 0.0;
    for item in recent {
        last = item;
        moved += item.delta;
    }
    if lifted - last.time > RULES.recent * 0.75 {
        0.0
    } else if std::ptr::eq(first, last) {
        last.delta * 120.0
    } else {
        moved / (last.time - first.time).max(1.0 / 120.0)
    }
}

/// # Safety
/// Lend count initialized samples, or null with count zero.
#[no_mangle]
pub unsafe extern "C" fn phantom_paging_speed(
    moves: *const Sample,
    count: usize,
    lifted: f64,
) -> f64 {
    speed(unsafe { read(moves, count) }, lifted)
}

#[repr(C)]
pub struct Spring {
    stiffness: f64,
    friction: f64,
    velocity: f64,
    value: f64,
}

// Both normal paging and workspace arrival are critically damped. Core
// Animation supplies its own samples, so skip exp at the initial frame.
#[no_mangle]
pub extern "C" fn phantom_paging_spring(response: f64, velocity: f64, time: f64) -> Spring {
    let w = std::f64::consts::TAU / response;
    let velocity = if velocity.is_finite() { velocity } else { 0.0 };
    Spring {
        stiffness: w * w,
        friction: 2.0 * w * RULES.damping,
        velocity,
        value: if time > 0.0 {
            (1.0 + (w - velocity) * time) * (-w * time).exp()
        } else {
            1.0
        },
    }
}

#[no_mangle]
pub extern "C" fn phantom_paging_parting(
    scroll: bool,
    began: bool,
    ended: bool,
    momentum: bool,
    time: f64,
    held: f64,
) -> u8 {
    if !scroll || (time > held && began) {
        0
    } else if time > held && (ended || momentum) {
        1
    } else {
        2
    }
}

#[repr(C)]
#[derive(Default)]
pub struct Wheel {
    sum: f64,
    way: f64,
    last: f64,
    turned: f64,
    repeating: bool,
}

#[repr(C)]
pub struct WheelResult {
    across: f64,
    step: isize,
}

impl Wheel {
    fn turn(&mut self, dx: f64, precise: bool, time: f64) -> isize {
        let pause = if self.repeating {
            RULES.quiet
        } else {
            RULES.gather
        };
        if time - self.last > pause || (self.way != 0.0 && (dx < 0.0) != (self.way < 0.0)) {
            self.sum = 0.0;
            self.repeating = false;
        }
        self.way = dx;
        self.last = time;
        if self.repeating && time - self.turned < RULES.hold {
            return 0;
        }
        self.sum += dx;
        if self.sum.abs() < if precise { RULES.points } else { RULES.notches } {
            return 0;
        }
        self.sum = 0.0;
        self.turned = time;
        self.repeating = true;
        if dx < 0.0 {
            1
        } else {
            -1
        }
    }
}

/// # Safety
/// Lend a zero-initialized, exclusive wheel across events. Null queries
/// only the dominant axis without changing the gesture.
#[no_mangle]
pub unsafe extern "C" fn phantom_paging_wheel(
    wheel: *mut Wheel,
    dx: f64,
    dy: f64,
    precise: bool,
    shift: bool,
    time: f64,
) -> WheelResult {
    let (x, y) = if shift && !precise && dx == 0.0 {
        (dy, 0.0)
    } else {
        (dx, dy)
    };
    let mut result = WheelResult {
        across: 0.0,
        step: 0,
    };
    let state = unsafe { wheel.as_mut() };
    if x != 0.0 && x.abs() > y.abs() {
        result.across = x;
        if let Some(state) = state {
            result.step = state.turn(x, precise, time);
        }
    } else if dx != 0.0 || dy != 0.0 {
        if let Some(state) = state {
            *state = Wheel::default();
        }
    }
    result
}

#[repr(C)]
pub struct Drag {
    slot: usize,
    first: usize,
    end: usize,
    shift: f64,
}

// All displaced marks move the same distance. Return the half-open run
// once for the rendered row instead of searching for the lifted ID per mark.
#[no_mangle]
pub extern "C" fn phantom_workspace_drag(count: usize, from: usize, lift: f64, pitch: f64) -> Drag {
    if from >= count || pitch <= 0.0 {
        return Drag {
            slot: from.min(count),
            first: 0,
            end: 0,
            shift: 0.0,
        };
    }
    let slot = from
        .saturating_add_signed((lift / pitch).round() as isize)
        .min(count - 1);
    if slot > from {
        Drag {
            slot,
            first: from + 1,
            end: slot + 1,
            shift: -pitch,
        }
    } else {
        Drag {
            slot,
            first: slot,
            end: from,
            shift: pitch,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follow_builds_only_the_visible_neighbor_and_resists_past_the_edge() {
        let at_home = phantom_paging_follow(0.0, 240.0, true, true);
        assert!(!at_home.build);
        let moving = phantom_paging_follow(-180.0, 240.0, true, true);
        assert!(moving.build);
        assert_eq!(
            (moving.offset, moving.toward, moving.opacity),
            (-90.0, 1, 0.375)
        );
        let reverse = phantom_paging_follow(180.0, 240.0, true, true);
        assert_eq!((reverse.offset, reverse.toward), (90.0, -1));
        let edge = phantom_paging_follow(-200.0, 240.0, true, false);
        assert!(!edge.build && edge.offset < -14.0 && edge.offset > -15.0);
        let far = phantom_paging_follow(-2000.0, 240.0, false, true);
        assert!(far.build && far.offset < -240.0 && far.offset > -480.0);
        assert_eq!(far.opacity, 1.0);
    }

    #[test]
    fn velocity_reversals_ties_and_edges_use_the_same_spring_anchor() {
        let release = |x, speed| phantom_paging_release(x, speed, 200.0, true, true);
        assert_eq!(release(-100.0, -4.999).step, 0);
        assert_eq!(release(100.0, 0.0).step, 0);
        assert_eq!(release(-1.0, -5.0).step, 1);
        assert_eq!(release(1.0, 5.0).step, -1);
        assert_eq!(release(-169.0, 5.0).step, 0);
        assert_eq!(release(169.0, -5.0).step, 0);
        assert_eq!(release(-199.75, -80.0).pace, 0.0);
        let next = release(-160.0, -80.0);
        assert_eq!(
            (next.target, next.velocity, next.pace),
            (-200.0, -40.0, 1.0)
        );
        assert_eq!(
            phantom_paging_release(-5.0, -80.0, 200.0, true, false).step,
            0
        );
        assert_eq!(
            phantom_paging_release(5.0, 80.0, 200.0, false, true).step,
            0
        );
        assert_eq!(phantom_paging_release(5.0, 80.0, 0.0, true, true).step, 0);
    }

    #[test]
    fn speed_ignores_the_initial_delta_and_fingers_that_pause() {
        let sample = |time, delta| Sample { time, delta };
        assert_eq!(speed(&[], 1.0), 0.0);
        assert_eq!(speed(&[sample(1.0, -2.0)], 1.0), -240.0);
        assert_eq!(speed(&[sample(1.0, -2.0)], 1.05), 0.0);
        assert_eq!(speed(&[sample(1.0, 9.0), sample(1.0, -3.0)], 1.0), -360.0);
        let moves = [sample(0.0, 700.0), sample(0.1, 80.0), sample(0.14, -4.0)];
        assert!((speed(&moves, 0.15) + 100.0).abs() < 1e-9);
    }

    #[test]
    fn wheel_tracks_reversals_and_separates_vertical_scroll_from_zero_motion() {
        let mut state = Wheel::default();
        let mut turn =
            |x, y, time| unsafe { phantom_paging_wheel(&mut state, x, y, false, true, time) };
        assert_eq!(turn(0.0, -1.0, 0.0).step, 0);
        assert_eq!(turn(0.0, 0.0, 0.01).across, 0.0);
        assert_eq!(turn(0.0, -1.0, 0.02).step, 1);
        assert_eq!(turn(-3.0, 0.0, 0.13).step, 0);
        assert_eq!(turn(-3.0, 0.0, 0.22).step, 0);
        assert_eq!(turn(-3.0, 0.0, 0.28).step, 1);
        assert_eq!(turn(2.0, 0.0, 0.29).step, -1);
        assert_eq!(turn(1.0, 2.0, 0.30).across, 0.0);
        assert_eq!(turn(2.0, 0.0, 0.31).step, -1);
    }

    #[test]
    fn workspace_drag_rounds_ties_away_from_origin_and_clamps_both_edges() {
        let right = phantom_workspace_drag(6, 1, 34.5, 23.0);
        assert_eq!(
            (right.slot, right.first, right.end, right.shift),
            (3, 2, 4, -23.0)
        );
        let left = phantom_workspace_drag(6, 4, -15.0, 10.0);
        assert_eq!(
            (left.slot, left.first, left.end, left.shift),
            (2, 2, 4, 10.0)
        );
        assert_eq!(phantom_workspace_drag(6, 4, 2000.0, 10.0).slot, 5);
        assert_eq!(phantom_workspace_drag(6, 4, -2000.0, 10.0).slot, 0);
        assert_eq!(phantom_workspace_drag(0, 0, -2.0, 0.0).slot, 0);
    }

    #[test]
    fn spring_samples_and_parting_are_stable_when_monitors_change_order() {
        let at = phantom_paging_spring(0.2, f64::NAN, 0.05);
        assert_eq!(at.velocity, 0.0);
        assert!((at.value - 0.5344).abs() < 0.001);
        assert!(phantom_paging_spring(0.3, 0.0, 0.05).value > at.value);
        assert_eq!(
            phantom_paging_parting(true, true, false, false, 1.0, 1.0),
            2
        );
        assert_eq!(phantom_paging_parting(true, true, false, true, 1.1, 1.0), 0);
        assert_eq!(
            phantom_paging_parting(true, false, true, false, 1.1, 1.0),
            1
        );
        assert_eq!(
            phantom_paging_parting(false, false, false, false, 1.0, 1.0),
            0
        );
    }
}
