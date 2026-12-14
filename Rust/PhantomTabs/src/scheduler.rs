//! Derive the live working set from the current row. A cached decision
//! must never outlive a navigation, a move to another window, or a close.
use super::write;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tier {
    Hot,
    Warm,
    Cold,
    Dormant,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Activity {
    visible: bool,
    recent: bool,
    sleeping: bool,
    pictured: bool,
    tier: u8,
    nearby: bool,
}

impl Activity {
    fn tier(&self) -> Tier {
        if self.sleeping {
            if self.pictured {
                Tier::Cold
            } else {
                Tier::Dormant
            }
        } else if self.visible || self.recent {
            Tier::Hot
        } else {
            Tier::Warm
        }
    }
}

// Preserve recent tabs and the first live neighbor on each side of the
// visible group. A restored row can contain hundreds of sleeping pages.
// Those pages already have their own wake path and need no live surface.
fn lifecycle(row: &mut [Activity]) {
    let mut before: Option<usize> = None;
    let mut after_visible = false;
    for i in 0..row.len() {
        let tier = row[i].tier();
        row[i].tier = tier as u8;
        row[i].nearby = tier == Tier::Hot;
        if matches!(tier, Tier::Cold | Tier::Dormant) {
            continue;
        }
        if row[i].visible {
            if let Some(left) = before {
                row[left].nearby = true;
            }
            after_visible = true;
        } else if after_visible {
            row[i].nearby = true;
            after_visible = false;
        }
        before = Some(i);
    }
}

/// # Safety
/// The caller must supply count initialized, exclusively writable records.
#[no_mangle]
pub unsafe extern "C" fn phantom_lifecycle(row: *mut Activity, count: usize) {
    lifecycle(unsafe { write(row, count) });
}

// Only the idle timer uses this budget. Critical pressure runs the
// dedicated, one-at-a-time relief path and never waits on this queue.
#[no_mangle]
pub extern "C" fn phantom_sleep_width(saving: bool, pressure: i32) -> usize {
    match pressure {
        4.. => 0,
        2.. => 1,
        _ if saving => 2,
        _ => 4,
    }
}

// WebKit applies this preference when detached. A user's Energy Saver
// choice takes precedence, as it did for a newly created WKWebView.
#[no_mangle]
pub extern "C" fn phantom_inactive(slow: bool, saving: bool) -> u8 {
    if saving {
        2
    } else {
        u8::from(slow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entire_row_is_not_the_working_set() {
        let mut row = vec![Activity::default(); 120];
        for t in &mut row[..96] {
            t.sleeping = true;
        }
        row[10].pictured = true;
        row[103].visible = true;
        row[98].recent = true;
        row[113].recent = true;
        lifecycle(&mut row);
        let near: Vec<usize> = row
            .iter()
            .enumerate()
            .filter_map(|(i, t)| t.nearby.then_some(i))
            .collect();
        assert_eq!(near, [98, 102, 103, 104, 113]);
        assert_eq!(row[10].tier, Tier::Cold as u8);
        assert_eq!(row[11].tier, Tier::Dormant as u8);
        assert_eq!(row[98].tier, Tier::Hot as u8);
        assert_eq!(row[99].tier, Tier::Warm as u8);
    }

    #[test]
    fn split_neighbors_skip_sleepers_and_recompute_after_wake() {
        let mut row = [Activity::default(); 8];
        row[2].visible = true;
        row[3].visible = true;
        row[4].sleeping = true;
        row[4].recent = true;
        lifecycle(&mut row);
        assert_eq!(
            row.map(|t| t.nearby),
            [false, true, true, true, false, true, false, false]
        );
        row[4].sleeping = false;
        lifecycle(&mut row);
        assert_eq!(
            row.map(|t| t.nearby),
            [false, true, true, true, true, false, false, false]
        );
        lifecycle(&mut []);
    }

    #[test]
    fn live_sweep_budget_respects_power_and_critical_relief() {
        assert_eq!(phantom_sleep_width(false, 1), 4);
        assert_eq!(phantom_sleep_width(true, 1), 2);
        assert_eq!(phantom_sleep_width(true, 2), 1);
        assert_eq!(phantom_sleep_width(false, 4), 0);
        assert_eq!(phantom_inactive(false, false), 0);
        assert_eq!(phantom_inactive(true, false), 1);
        assert_eq!(phantom_inactive(false, true), 2);
        assert_eq!(phantom_inactive(true, true), 2);
    }
}
