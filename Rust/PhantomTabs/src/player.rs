//! Per-window background playback. Only a start or a resume changes the
//! newest-first row. Frequent metadata and visibility updates just walk it.
use crate::{browser::IdWrapper, read};

type Id = [u8; 16];

#[repr(C)]
pub struct Rules {
    delay: f64,
    cover_wait: f64,
    patience: f64,
    handoff: f64,
}

const RULES: Rules = Rules {
    delay: 0.4,
    cover_wait: 0.6,
    patience: 300.0,
    handoff: 3.0,
};

#[repr(C)]
pub struct Source {
    id: Id,
    started: f64,
    stopped: f64,
    paused: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Media {
    duration: f64,
    present: bool,
    named: bool,
    playing: bool,
    live: bool,
    loops: bool,
    cover: bool,
    visible: bool,
    elsewhere: bool,
}

impl Media {
    fn notification(self) -> bool {
        self.duration > 0.0 && self.duration <= 3.0 && !self.live && !self.loops
    }
}

#[repr(C)]
#[derive(Default)]
pub struct Stage {
    face: Id,
    now: f64,
    showing: bool,
    immediate: bool,
}

#[repr(C)]
pub struct Plan {
    order: *const usize,
    count: usize,
    deadline: f64,
    clear: bool,
}

#[derive(Default)]
pub struct Player {
    sources: Vec<Source>,
    order: Vec<usize>,
    lead: Option<Id>,
    chosen_paused: Option<Id>,
    wanted: Option<f64>,
}

impl Player {
    fn heard(&mut self, id: Id, now: f64, playing: bool, restart: bool) {
        if let Some(index) = self.sources.iter().position(|s| s.id == id) {
            let source = &mut self.sources[index];
            if !playing {
                if !source.paused {
                    source.paused = true;
                    source.stopped = now;
                }
                return;
            }
            if !source.paused && !restart {
                return;
            }
            self.sources.remove(index);
        } else if !playing {
            // A page first heard paused has never earned controls.
            return;
        }
        let slot = self.sources.partition_point(|s| s.started >= now);
        self.sources.insert(
            slot,
            Source {
                id,
                started: now,
                stopped: 0.0,
                paused: false,
            },
        );
    }

    fn promote(&mut self, id: Id, playing: bool) {
        self.lead = Some(id);
        self.chosen_paused = (!playing).then_some(id);
    }

    fn plan(&mut self, media: &[Media], stage: Stage) -> Plan {
        let now = stage.now;
        let mut deadline = f64::INFINITY;
        let mut departed = false;
        let mut first = None;
        let mut held = None;
        let mut playing = None;
        let mut chosen = None;
        self.order.clear();

        // Preserve input slots for Swift even as closed or expired sources
        // disappear. A source on screen or on a call can return later.
        let mut input = media.iter().enumerate();
        self.sources.retain(|source| {
            let Some((slot, &item)) = input.next() else {
                return false;
            };
            if !item.present {
                return false;
            }
            let visible = item.visible || item.elsewhere;
            if visible && stage.showing && source.id == stage.face {
                departed = true;
            }
            if !item.named
                || (!item.playing && source.paused && now - source.stopped >= RULES.patience)
            {
                return false;
            }
            if visible || item.notification() {
                return true;
            }
            let candidate = (source.id, slot, source.paused.then_some(source.stopped));
            first.get_or_insert(candidate);
            if self.lead == Some(source.id) {
                held = Some(candidate);
            }
            if !item.playing && self.chosen_paused == Some(source.id) {
                chosen = Some(source.id);
            }
            if item.playing && playing.is_none() {
                playing = Some((source.id, slot));
            }
            if source.paused {
                deadline = deadline.min((source.stopped + RULES.patience + 0.05).max(now + 0.5));
            }
            self.order.push(slot);
            true
        });
        self.chosen_paused = chosen;

        let mut top = held.or(first);
        if let (Some((id, slot, Some(since))), Some((next, index))) = (top, playing) {
            if !media[slot].playing && chosen != Some(id) {
                if now - since >= RULES.handoff {
                    top = Some((next, index, None));
                } else {
                    deadline = deadline.min(since + RULES.handoff + 0.02);
                }
            }
        }
        // Only a playing source brings up a hidden player.
        if !stage.showing && top.is_some_and(|(_, slot, _)| !media[slot].playing) {
            top = playing.map(|(id, slot)| (id, slot, None));
        }
        self.lead = top.map(|(id, _, _)| id);
        let mut show = false;
        let clear = top.is_none() || departed;
        if let Some((_, slot, _)) = top {
            if let Some(index) = self.order.iter().position(|&s| s == slot) {
                self.order[..=index].rotate_right(1);
            }
            show = true;
            if (!stage.showing || departed) && !stage.immediate {
                let since = *self.wanted.get_or_insert(now);
                let waited = now - since;
                let latest = RULES.delay + RULES.cover_wait;
                show = waited >= RULES.delay && (media[slot].cover || waited >= latest);
                if !show {
                    let wait = if waited < RULES.delay {
                        RULES.delay
                    } else {
                        latest
                    };
                    deadline = deadline.min(since + wait + 0.01);
                }
            }
        }
        if top.is_none() || show {
            self.wanted = None;
        }
        Plan {
            order: self.order.as_ptr(),
            count: if show { self.order.len() } else { 0 },
            deadline,
            clear,
        }
    }
}

#[no_mangle]
pub extern "C" fn phantom_player_rules() -> Rules {
    RULES
}

#[no_mangle]
pub extern "C" fn phantom_player_new() -> *mut Player {
    Box::into_raw(Box::new(Player::default()))
}

/// # Safety
/// Release one owned player exactly once.
#[no_mangle]
pub unsafe extern "C" fn phantom_player_free(player: *mut Player) {
    if !player.is_null() {
        drop(unsafe { Box::from_raw(player) })
    }
}

/// # Safety
/// Pass an exclusive live player. Read current metadata in the next plan.
#[no_mangle]
pub unsafe extern "C" fn phantom_player_heard(
    player: *mut Player,
    id: IdWrapper,
    now: f64,
    playing: bool,
    restart: bool,
) {
    unsafe { &mut *player }.heard(id.bytes, now, playing, restart)
}

/// # Safety
/// Pass an exclusive live player and a current secondary source.
#[no_mangle]
pub unsafe extern "C" fn phantom_player_promote(player: *mut Player, id: IdWrapper, playing: bool) {
    unsafe { &mut *player }.promote(id.bytes, playing)
}

/// # Safety
/// Borrow a live player and a writable count. Sources expire on mutation.
#[no_mangle]
pub unsafe extern "C" fn phantom_player_sources(
    player: *const Player,
    count: *mut usize,
) -> *const Source {
    let player = unsafe { &*player };
    unsafe { *count = player.sources.len() };
    player.sources.as_ptr()
}

/// # Safety
/// Pass an exclusive live player and count inputs in borrowed source order.
/// The result's order indexes those inputs until the next player mutation.
#[no_mangle]
pub unsafe extern "C" fn phantom_player_plan(
    player: *mut Player,
    media: *const Media,
    count: usize,
    stage: Stage,
) -> Plan {
    unsafe { &mut *player }.plan(unsafe { read(media, count) }, stage)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Id = [1; 16];
    const B: Id = [2; 16];
    const C: Id = [3; 16];

    fn song() -> Media {
        Media {
            present: true,
            named: true,
            playing: true,
            ..Media::default()
        }
    }

    fn up(face: Id, now: f64) -> Stage {
        Stage {
            face,
            showing: true,
            now,
            ..Stage::default()
        }
    }

    fn down(now: f64) -> Stage {
        Stage {
            now,
            ..Stage::default()
        }
    }

    #[test]
    fn only_active_media_can_raise_and_artwork_waits_once() {
        let mut p = Player::default();
        p.heard(A, 1.0, false, false);
        assert!(p.sources.is_empty());
        p.heard(A, 2.0, true, false);
        let start = p.plan(&[song()], down(2.0));
        assert_eq!(start.count, 0);
        assert!((start.deadline - 2.41).abs() < 1e-8);
        let waiting = p.plan(&[song()], down(2.5));
        assert!((waiting.deadline - 3.01).abs() < 1e-8);
        assert_eq!(p.plan(&[song()], down(3.0)).count, 1);
        p.heard(A, 4.0, false, false);
        let paused = Media {
            playing: false,
            ..song()
        };
        assert_eq!(p.plan(&[paused], down(4.0)).count, 0);
        p.heard(A, 5.0, true, false);
        assert_eq!(p.plan(&[song()], down(5.0)).count, 0);
        let art = Media {
            cover: true,
            ..song()
        };
        assert_eq!(p.plan(&[art], down(5.5)).count, 1);
    }

    #[test]
    fn metadata_does_not_steal_the_lead_or_reorder_and_resume_does() {
        let mut p = Player::default();
        p.heard(A, 0.0, true, false);
        p.plan(&[song()], up(A, 0.0));
        p.heard(B, 1.0, true, false);
        p.heard(C, 2.0, true, false);
        p.heard(B, 3.0, true, false);
        let result = p.plan(&[song(); 3], up(A, 4.0));
        assert_eq!(result.count, 3);
        assert_eq!(p.order, [2, 0, 1]);
        assert_eq!(p.sources[0].id, C);
        p.heard(B, 4.0, false, false);
        p.heard(B, 5.0, true, false);
        p.plan(&[song(); 3], up(A, 5.0));
        assert_eq!(p.sources[0].id, B);
        assert_eq!(p.lead, Some(A));
    }

    #[test]
    fn yield_then_promotion_and_expiry_share_the_next_wake() {
        let mut p = Player::default();
        p.heard(A, 0.0, true, false);
        p.plan(&[song()], up(A, 0.0));
        p.heard(B, 1.0, true, false);
        p.heard(A, 2.0, false, false);
        p.heard(A, 3.0, false, false);
        let row = [
            song(),
            Media {
                playing: false,
                ..song()
            },
        ];
        let pending = p.plan(&row, up(A, 4.99));
        assert!((pending.deadline - 5.02).abs() < 1e-8);
        assert_eq!(p.order, [1, 0]);
        p.plan(&row, up(A, 5.0));
        assert_eq!(p.lead, Some(B));
        p.promote(A, false);
        let selected = p.plan(&row, up(B, 20.0));
        assert!((selected.deadline - 302.05).abs() < 1e-8);
        assert_eq!(p.lead, Some(A));
        assert_eq!(p.order, [1, 0]);
        let expired = p.plan(&row, up(A, 302.0));
        assert!(expired.deadline.is_infinite());
        assert_eq!(p.lead, Some(B));
        assert_eq!(p.chosen_paused, None);
        assert_eq!(p.sources.len(), 1);
    }

    #[test]
    fn visibility_restarts_delay_but_a_closed_source_swaps_immediately() {
        for visible in [false, true] {
            let mut p = Player::default();
            p.heard(A, 0.0, true, false);
            p.heard(B, 1.0, true, false);
            p.plan(&[song(); 2], up(B, 1.0));
            let moved = Media {
                visible,
                elsewhere: !visible,
                ..song()
            };
            let hide = p.plan(&[moved, song()], up(B, 2.0));
            assert!(hide.clear && hide.count == 0);
            assert!((hide.deadline - 2.41).abs() < 1e-8);
            assert_eq!(p.plan(&[moved, song()], down(3.0)).count, 1);
            assert_eq!(p.lead, Some(A));
            let swap = p.plan(&[song(), Media::default()], up(A, 4.0));
            assert!(!swap.clear && swap.count == 1);
            assert_eq!(p.lead, Some(B));
        }
    }

    #[test]
    fn notification_limits_and_pruning_preserve_original_slots() {
        let mut p = Player::default();
        p.heard(A, 1.0, true, false);
        p.heard(B, 2.0, true, false);
        p.heard(C, 3.0, true, false);
        let ping = Media {
            duration: 3.0,
            ..song()
        };
        let short_loop = Media {
            loops: true,
            ..ping
        };
        let live = Media { live: true, ..ping };
        p.plan(&[ping, short_loop, live], up(B, 4.0));
        assert_eq!(p.order, [1, 2]);
        p.plan(
            &[
                Media::default(),
                Media {
                    named: false,
                    ..song()
                },
                live,
            ],
            up(B, 5.0),
        );
        assert_eq!(p.order, [2]);
        assert_eq!(p.sources.len(), 1);
        assert_eq!(p.sources[0].id, A);
        assert_eq!(p.plan(&[song()], up(A, 6.0)).count, 1);
        assert_eq!(p.order, [0]);
    }
}
