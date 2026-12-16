//! Terminal presentation transitions. A timer tick, an OSC status and an
//! ordinary window title can arrive in any order. Keep only scalar state.
use super::{read, status::clean_title, terminals::phantom_indicator};

#[repr(C)]
#[derive(Default)]
pub struct DisplayState {
    pub(super) said_by: i32,
    pub(super) state: u8,
    pub(super) unseen: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Event {
    group: i32,
    state: u8,
    command: u8,
    report: u8,
    assigning: bool,
    said: bool,
    agent: bool,
}

#[repr(C)]
#[derive(Debug, Eq, PartialEq)]
pub struct DisplayResult {
    title: u8,
    pose: u8,
    running: bool,
    unseen: bool,
}

impl DisplayState {
    fn update(&mut self, event: Event, active: bool) -> DisplayResult {
        // Reassign even if the text is byte-for-byte identical. A prompt and
        // a child can set the same title but only the child's title counts.
        if event.assigning {
            self.said_by = event.group;
        }
        let foreground = event.command != 0;
        let mark = phantom_indicator(self.state, event.state, active, foreground, self.unseen);
        self.state = event.state;
        self.unseen = mark.unseen;
        let title = match () {
            _ if !foreground => 0,
            _ if event.report == 2 => 1,
            // A present but empty report suppresses the ordinary title.
            _ if event.report == 0 && event.said && event.group == self.said_by => 2,
            _ if event.agent => 3,
            _ if event.command == 2 => 4,
            _ => 0,
        };
        DisplayResult {
            title,
            pose: mark.state,
            running: foreground && !event.agent && mark.state == 0,
            unseen: mark.unseen,
        }
    }
}

/// # Safety
/// Lend an exclusive initialized state for a single terminal session.
#[no_mangle]
pub unsafe extern "C" fn phantom_display_event(
    state: *mut DisplayState,
    event: Event,
    active: bool,
) -> DisplayResult {
    unsafe { &mut *state }.update(event, active)
}

// Most spinner frames preserve the complete clean suffix. Only inspect the
// new prefix in that case. An internal control or changed suffix takes the
// ordinary full cleanup path so Unicode and canonical equality stay intact.
fn same_title(input: &[u8], shown: &[u8], classify: impl Fn(u32) -> u8) -> bool {
    let Some(prefix) = input.strip_suffix(shown) else {
        return false;
    };
    if prefix.is_empty() {
        return true;
    }
    let Ok(prefix) = std::str::from_utf8(prefix) else {
        return false;
    };
    let mut empty = true;
    clean_title(prefix, classify, |_| empty = false);
    empty
}

/// # Safety
/// Lend two readable UTF-8 buffers of the specified sizes. The shown title
/// must already be clean. The Unicode classifier is synchronous.
#[no_mangle]
pub unsafe extern "C" fn phantom_display_same_title(
    input: *const u8,
    length: usize,
    shown: *const u8,
    size: usize,
    classify: extern "C" fn(u32) -> u8,
) -> bool {
    same_title(
        unsafe { read(input, length) },
        unsafe { read(shown, size) },
        |scalar| classify(scalar),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_and_child_titles_remain_distinct_even_for_identical_text() {
        let mut display = DisplayState::default();
        let mut event = Event {
            said: true,
            assigning: true,
            ..Event::default()
        };
        assert_eq!(display.update(event, false).title, 0);
        event.group = 4;
        event.command = 2;
        event.assigning = false;
        assert_eq!(display.update(event, false).title, 4);
        event.assigning = true;
        assert_eq!(display.update(event, false).title, 2);
        event.assigning = false;
        event.report = 2;
        assert_eq!(display.update(event, false).title, 1);
        event.report = 1;
        assert_eq!(display.update(event, false).title, 4);
        event.report = 0;
        assert_eq!(display.update(event, false).title, 2);
        event.group = 7;
        event.agent = true;
        assert_eq!(display.update(event, false).title, 3);
    }

    #[test]
    fn unseen_result_survives_shell_return_but_not_a_visit() {
        let mut display = DisplayState::default();
        let mut event = Event {
            group: 6,
            command: 1,
            ..Event::default()
        };
        let initial = display.update(event, false);
        assert!(initial.running && initial.title == 0);
        event.state = 2;
        let busy = display.update(event, false);
        assert!(!busy.running && busy.pose == 2);
        event.state = 4;
        let finished = display.update(event, false);
        assert!(finished.unseen && finished.pose == 4);
        event.group = 0;
        event.command = 0;
        assert_eq!(display.update(event, false), finished);
        let seen = display.update(event, true);
        assert!(!seen.unseen && seen.pose == 0);
        assert_eq!(display.update(event, false), seen);
    }

    #[test]
    fn spinner_comparison_does_not_reclassify_the_clean_suffix() {
        let shown = "編集中📁".as_bytes();
        let classify = |scalar| match scalar {
            0x202e => 1,
            0x2605 => 2,
            _ => panic!("already-clean text should not be classified"),
        };
        assert!(same_title("★ \u{202e}編集中📁".as_bytes(), shown, classify));
        assert!(!same_title("a★ 編集中📁".as_bytes(), shown, classify));
        assert!(!same_title("★ 編集".as_bytes(), shown, classify));
        assert!(same_title("★ ".as_bytes(), b"", classify));
        assert!(!same_title(&[0xff], b"", classify));
    }
}
