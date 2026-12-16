//! PTY ownership is sampled before filtering an event. Never delay a foreground
//! transition or hide a pending completion from its next visibility check.
use crate::{read, terminal_display::DisplayState};

fn changed_path(path: &[u8], shown: &[u8]) -> isize {
    // A displayed path came from an earlier NUL-terminated vnode path.
    // Exact matches need neither a scalar scan nor a replacement String.
    if path.starts_with(shown) && (path.len() == shown.len() || path[shown.len()] == 0) {
        return -1;
    }
    path.iter().position(|&b| b == 0).unwrap_or(path.len()) as isize
}

/// # Safety
/// Borrow an initialized kernel field and a NUL-free displayed UTF-8 path.
/// The result is the length of the path prefix, or -1 when unchanged.
#[no_mangle]
pub unsafe extern "C" fn phantom_watch_directory(
    path: *const u8,
    capacity: usize,
    shown: *const u8,
    length: usize,
) -> isize {
    changed_path(unsafe { read(path, capacity) }, unsafe {
        read(shown, length)
    })
}

// Message and token-count updates still reach observers independently of
// the tab's face and title source. Even an unchanged title can be a fresh
// assignment from a child that just took over the prompt.
#[no_mangle]
pub extern "C" fn phantom_watch_refresh(
    previous: DisplayState,
    group: i32,
    status: u8,
    command: bool,
    assigning: bool,
    title_changed: bool,
) -> bool {
    previous.unseen
        || command
        || previous.state != status
        || title_changed
        || (assigning && previous.said_by != group)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stop_at_the_kernel_terminator_without_losing_prefix_changes() {
        assert_eq!(changed_path(b"/work\0old", b"/work"), -1);
        assert_eq!(changed_path(b"/work\0old", b"/work/shop"), 5);
        assert_eq!(changed_path(b"/work/shop\0", b"/work"), 10);
        assert_eq!(changed_path(b"/workshop", b"/work"), 9);
        assert_eq!(changed_path(b"/work", b"/work"), -1);
        assert_eq!(changed_path(b"\0tail", b"/work"), 0);
        assert_eq!(changed_path(b"/\xff\0", b"/work"), 2);
        assert_eq!(changed_path(b"", b""), -1);
    }

    #[test]
    fn suppressed_events_cannot_reassign_a_title_or_hide_a_completion() {
        let last = || DisplayState {
            said_by: 11,
            state: 2,
            unseen: false,
        };
        assert!(!phantom_watch_refresh(last(), 11, 2, false, true, false));
        assert!(!phantom_watch_refresh(last(), 17, 2, false, false, false));
        assert!(phantom_watch_refresh(last(), 17, 2, false, true, false));
        assert!(phantom_watch_refresh(last(), 11, 2, true, false, false));
        assert!(phantom_watch_refresh(last(), 11, 2, false, false, true));
        assert!(phantom_watch_refresh(last(), 11, 3, false, false, false));
        assert!(phantom_watch_refresh(
            DisplayState {
                unseen: true,
                ..last()
            },
            11,
            2,
            false,
            false,
            false
        ));
    }
}
