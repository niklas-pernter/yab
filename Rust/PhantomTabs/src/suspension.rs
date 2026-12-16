//! Suspension is a short-lived decision, never a cached verdict. Ask the
//! host for expensive observations only as their precedence is reached.

#[repr(C)]
#[derive(Default)]
pub struct Activity {
    since_audio: f64,
    audio_grace: f64,
    front: bool,
    split: bool,
    blank: bool,
    asleep: bool,
    terminal: bool,
    page: bool,
    loading: bool,
    audio: bool,
    floating: bool,
    pip: bool,
    document: bool,
    chromium: bool,
    bench: bool,
    worker: bool,
    agent_reload: bool,
    pin: bool,
    kept: bool,
    folder_placed: bool,
    sweep: bool,
    skip_front: bool,
    skip_loading: bool,
    skip_bench: bool,
    skip_pin: bool,
    skip_kept: bool,
    skip_site: bool,
    skip_notices: bool,
    captured: bool,
    camera: bool,
    microphone: bool,
    screen: bool,
    downloading: bool,
    answering: bool,
    opener: bool,
    children_checked: bool,
    waiting: bool,
    activity_checked: bool,
    unavailable: bool,
    site_checked: bool,
    site: bool,
    notices_checked: bool,
    notices: bool,
}

#[repr(u8)]
#[derive(PartialEq, Eq, Debug)]
enum Step {
    Allow,
    Front,
    Split,
    Blank,
    Asleep,
    Terminal,
    NoPage,
    Loading,
    Audio,
    RecentAudio,
    Floating,
    Picture,
    Document,
    Call,
    Download,
    Answer,
    Opener,
    Waiting,
    Unavailable,
    Bench,
    Pin,
    Kept,
    Site,
    Notices,
    Capture = 25,
    Children,
    Activity,
    CheckSite,
    CheckNotices,
}

fn decide(a: &Activity) -> Step {
    use Step::*;
    let pin = a.pin && !a.skip_pin;
    let kept = a.kept && !a.folder_placed && !a.skip_kept;
    let bench = a.bench && !(a.skip_bench || a.agent_reload && a.worker);
    match () {
        _ if a.front && !a.skip_front => Front,
        _ if a.split => Split,
        _ if a.blank => Blank,
        _ if a.asleep => Asleep,
        _ if a.terminal => Terminal,
        _ if !a.page => NoPage,
        _ if a.loading && !a.skip_loading => Loading,
        _ if a.audio => Audio,
        _ if a.since_audio < a.audio_grace => RecentAudio,
        _ if a.floating => Floating,
        _ if a.pip => Picture,
        _ if a.document => Document,
        // Idle and pressure sweeps only need eligibility. Avoid probing
        // retained pages. A bench reason can be waived under pressure, so
        // still look for higher priority protections on those pages.
        _ if a.sweep && !bench && pin => Pin,
        _ if a.sweep && !bench && kept => Kept,
        _ if !a.captured => Capture,
        _ if a.camera || a.microphone || a.chromium && a.screen => Call,
        _ if a.downloading => Download,
        _ if a.answering => Answer,
        _ if a.opener => Opener,
        _ if !a.children_checked => Children,
        _ if a.waiting => Waiting,
        _ if a.chromium && !a.activity_checked => Activity,
        _ if a.chromium && a.unavailable => Unavailable,
        _ if bench => Bench,
        _ if pin => Pin,
        _ if kept => Kept,
        _ if !a.skip_site && !a.site_checked => CheckSite,
        _ if !a.skip_site && a.site => Site,
        _ if !a.skip_notices && !a.notices_checked => CheckNotices,
        _ if !a.skip_notices && a.notices => Notices,
        _ => Allow,
    }
}

#[no_mangle]
pub extern "C" fn phantom_sleep_guard(activity: &Activity) -> u8 {
    decide(activity) as u8
}

#[derive(Default, Clone, Copy)]
#[repr(C)]
pub struct Visit {
    moved: bool,
    gone: bool,
    same_page: bool,
    same_document: bool,
    idle: bool,
    stopped: bool,
    enabled: bool,
    revisited: bool,
    manual: bool,
    requested_front: bool,
    same_visit: bool,
}

// The original on-screen waiver expires on the very next visit. A user
// returning to a page during an automatic attempt cancels it even if they
// switch away again before the draft or snapshot reply.
#[no_mangle]
pub extern "C" fn phantom_sleep_visit(v: Visit) -> u8 {
    if v.moved
        || v.gone
        || !v.same_page
        || !v.same_document
        || (v.idle && (v.stopped || !v.enabled || v.revisited))
    {
        1
    } else if v.manual && v.requested_front && v.same_visit {
        2
    } else if !v.manual && !v.same_visit {
        3
    } else {
        0
    }
}

// A timeout is distinct from an explicit clean answer. The last known
// draft still blocks a timed-out urgent attempt. Process ownership is
// checked live by the host only for the timeout path.
#[no_mangle]
pub extern "C" fn phantom_sleep_reply(answer: u8, draft: bool, urgent: bool, deaf: bool) -> u8 {
    match answer {
        0 if draft => 0,            // preserve draft
        0 if !urgent && !deaf => 1, // leave for the next sweep
        0 => 2,                     // check the unresponsive WebKit process
        1 if urgent => 3,           // discard without a snapshot
        1 => 4,                     // take a snapshot
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Activity {
        Activity {
            page: true,
            since_audio: f64::INFINITY,
            audio_grace: 60.,
            ..Activity::default()
        }
    }

    #[test]
    fn live_probes_are_requested_in_order_only_when_needed() {
        let mut tab = page();
        assert_eq!(decide(&tab), Step::Capture);
        tab.captured = true;
        assert_eq!(decide(&tab), Step::Children);
        tab.children_checked = true;
        assert_eq!(decide(&tab), Step::CheckSite);
        tab.site_checked = true;
        assert_eq!(decide(&tab), Step::CheckNotices);
        tab.notices_checked = true;
        assert_eq!(decide(&tab), Step::Allow);
        tab.chromium = true;
        assert_eq!(decide(&tab), Step::Activity);
        tab.activity_checked = true;
        tab.unavailable = true;
        assert_eq!(decide(&tab), Step::Unavailable);
        tab.waiting = true;
        assert_eq!(decide(&tab), Step::Waiting);
        tab.screen = true;
        assert_eq!(decide(&tab), Step::Call);
        tab.chromium = false;
        assert_eq!(decide(&tab), Step::Waiting);
    }

    #[test]
    fn waivers_do_not_override_a_terminal_media_or_live_capture() {
        let mut tab = Activity {
            front: true,
            terminal: true,
            loading: true,
            skip_loading: true,
            skip_front: true,
            skip_bench: true,
            skip_pin: true,
            skip_kept: true,
            skip_site: true,
            skip_notices: true,
            ..page()
        };
        assert_eq!(decide(&tab), Step::Terminal);
        tab.terminal = false;
        tab.audio = true;
        assert_eq!(decide(&tab), Step::Audio);
        tab.audio = false;
        tab.since_audio = 59.99;
        assert_eq!(decide(&tab), Step::RecentAudio);
        tab.since_audio = 60.;
        tab.document = true;
        assert_eq!(decide(&tab), Step::Document);
        tab.document = false;
        tab.captured = true;
        tab.microphone = true;
        assert_eq!(decide(&tab), Step::Call);
        tab.microphone = false;
        tab.downloading = true;
        assert_eq!(decide(&tab), Step::Download);
        tab.downloading = false;
        tab.answering = true;
        assert_eq!(decide(&tab), Step::Answer);
        tab.answering = false;
        tab.opener = true;
        assert_eq!(decide(&tab), Step::Opener);
    }

    #[test]
    fn a_sweep_skips_capture_for_hard_retention_but_not_bench_or_live_folder_rows() {
        let mut tab = Activity {
            sweep: true,
            pin: true,
            ..page()
        };
        assert_eq!(decide(&tab), Step::Pin);
        tab.bench = true;
        assert_eq!(decide(&tab), Step::Capture);
        tab.bench = false;
        tab.pin = false;
        tab.kept = true;
        assert_eq!(decide(&tab), Step::Kept);
        tab.folder_placed = true;
        assert_eq!(decide(&tab), Step::Capture);
        tab.captured = true;
        tab.children_checked = true;
        tab.bench = true;
        tab.agent_reload = true;
        assert_eq!(decide(&tab), Step::Bench);
        tab.worker = true;
        assert_eq!(decide(&tab), Step::CheckSite);
        tab.skip_site = true;
        assert_eq!(decide(&tab), Step::CheckNotices);
        tab.skip_notices = true;
        assert_eq!(decide(&tab), Step::Allow);
    }

    #[test]
    fn automatic_callbacks_are_bound_to_a_visit_and_watch_lifetime() {
        let tab = Visit {
            same_page: true,
            same_document: true,
            same_visit: true,
            enabled: true,
            idle: true,
            ..Visit::default()
        };
        assert_eq!(phantom_sleep_visit(tab), 0);
        assert_eq!(
            phantom_sleep_visit(Visit {
                stopped: true,
                ..tab
            }),
            1
        );
        assert_eq!(
            phantom_sleep_visit(Visit {
                same_page: false,
                ..tab
            }),
            1
        );
        assert_eq!(phantom_sleep_visit(Visit { moved: true, ..tab }), 1);
        assert_eq!(
            phantom_sleep_visit(Visit {
                same_document: false,
                ..tab
            }),
            1
        );
        assert_eq!(
            phantom_sleep_visit(Visit {
                enabled: false,
                ..tab
            }),
            1
        );
        assert_eq!(
            phantom_sleep_visit(Visit {
                same_visit: false,
                ..tab
            }),
            3
        );
        let manual = Visit {
            manual: true,
            idle: false,
            requested_front: true,
            ..tab
        };
        assert_eq!(phantom_sleep_visit(manual), 2);
        assert_eq!(
            phantom_sleep_visit(Visit {
                same_visit: false,
                ..manual
            }),
            0
        );
    }

    #[test]
    fn timeout_considers_the_last_draft_and_clean_answers_do_not() {
        for urgent in [false, true] {
            for deaf in [false, true] {
                assert_eq!(phantom_sleep_reply(2, false, urgent, deaf), 0);
                assert_eq!(phantom_sleep_reply(0, true, urgent, deaf), 0);
                assert_eq!(
                    phantom_sleep_reply(0, false, urgent, deaf),
                    if urgent || deaf { 2 } else { 1 }
                );
                assert_eq!(
                    phantom_sleep_reply(1, true, urgent, deaf),
                    if urgent { 3 } else { 4 }
                );
            }
        }
    }
}
