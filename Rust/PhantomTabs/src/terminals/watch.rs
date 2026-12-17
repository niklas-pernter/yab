//! One value per shell. No process handle, argument or environment survives a sample.
use super::{phantom_foreground, phantom_poll, Foreground};

#[repr(C)]
#[derive(Default)]
pub struct Watch {
    sampled: f64,
    directory_sampled: f64,
    shell: i32,
    group: i32,
    retry: bool,
}

const CLOCK: u8 = 1;
const PARKED_CLOCK: u8 = 2;
const PROGRESS: u8 = 3;
const EXIT_WATCHED_CLOCK: u8 = 4;
const PARKED_INTERVAL: f64 = 4.0;

/// # Safety
/// Read one initialized watch. Only back off once the host has an exit
/// notification for the current foreground process. A suspended job may
/// return to the prompt without exiting, so keep a bounded fallback.
#[no_mangle]
pub unsafe extern "C" fn phantom_watch_delay(
    watch: *const Watch,
    now: f64,
    parked: bool,
    observing_exit: bool,
) -> f64 {
    let watch = unsafe { &*watch };
    if parked && observing_exit && watch.group > 0 && !watch.retry {
        let age = now - watch.sampled;
        if (0.0..PARKED_INTERVAL).contains(&age) {
            return (PARKED_INTERVAL - age).max(1.0);
        }
    }
    1.0
}

/// # Safety
/// Pass exclusive initialized state and a PTY query which cannot reenter this watch.
#[no_mangle]
pub unsafe extern "C" fn phantom_watch(
    watch: *mut Watch,
    shell: i32,
    fd: i32,
    now: f64,
    source: u8,
    unresolved: bool,
    get_group: extern "C" fn(i32) -> i32,
) -> Foreground {
    let watch = unsafe { &mut *watch };
    let idle = Foreground {
        group: watch.group,
        command: false,
        directory: false,
    };
    let replaced = shell != watch.shell;
    // A newly launched program can publish its first title before its
    // arguments are available. Retry once on the shared clock, never on
    // every title or progress event.
    let periodic = matches!(source, CLOCK | PARKED_CLOCK | EXIT_WATCHED_CLOCK);
    let retry = periodic && unresolved && watch.retry;
    if source == EXIT_WATCHED_CLOCK
        && !replaced
        && !unresolved
        && !watch.retry
        && watch.group > 0
        && (0.0..PARKED_INTERVAL - 0.05).contains(&(now - watch.sampled))
    {
        return idle;
    }
    // Repeated progress from the same running job can reuse a recent PTY
    // sample. The report itself still reaches the tab immediately.
    let reusable = periodic || (source == PROGRESS && watch.group != 0 && !unresolved);
    if !replaced && !retry && !phantom_poll(watch.sampled, now, reusable) {
        return idle;
    }
    let group = get_group(fd);
    if group < 0 {
        // A failed query isn't evidence that the foreground job exited.
        return idle;
    }
    let mut plan = phantom_foreground(watch.group, shell, group);
    if replaced || plan.command {
        plan.command = true;
        plan.directory = true;
        watch.retry = plan.group != 0;
    } else if retry {
        plan.command = true;
        watch.retry = false;
    } else if !unresolved {
        watch.retry = false;
    }
    // Keep detecting foreground jobs every tick. Only the separate directory
    // lookup for a parked, unchanged prompt can wait until the next refresh.
    if matches!(source, PARKED_CLOCK | EXIT_WATCHED_CLOCK)
        && !plan.command
        && (0.0..PARKED_INTERVAL).contains(&(now - watch.directory_sampled))
    {
        plan.directory = false;
    }
    if plan.directory {
        watch.directory_sampled = now;
    }
    watch.sampled = now;
    watch.shell = shell;
    watch.group = plan.group;
    plan
}

#[repr(C)]
#[derive(Debug, Default, PartialEq)]
pub struct Program {
    length: usize,
    agent: u8,
}

// Only recognize executable names. A document called codex.md or the
// argument to "echo agy" must not enable agent-only terminal features.
fn named(word: &[u8], names: &[&[u8]]) -> bool {
    names.iter().any(|name| word.eq_ignore_ascii_case(name))
}

fn agent(name: &[u8]) -> u8 {
    let stem = match name.iter().rposition(|&b| b == b'.') {
        Some(i) if named(&name[i + 1..], &[b"js", b"cjs", b"mjs", b"sh", b"exe"]) => &name[..i],
        _ => name,
    };
    if named(stem, &[b"claude", b"claude-code"]) {
        1
    } else if named(stem, &[b"codex", b"codex-cli"]) {
        2
    } else if named(stem, &[b"gemini", b"gemini-cli"]) {
        3
    } else if named(stem, &[b"agy", b"antigravity", b"antigravity-cli"]) {
        4
    } else {
        0
    }
}

fn launcher(name: &[u8]) -> bool {
    named(
        name,
        &[
            b"node", b"nodejs", b"npx", b"bun", b"bunx", b"deno", b"bash", b"sh", b"zsh", b"env",
        ],
    )
}

fn basename(word: &[u8]) -> std::ops::Range<usize> {
    let Some(last) = word.iter().rposition(|&b| b != b'/') else {
        return 0..word.len().min(1);
    };
    let first = word[..last]
        .iter()
        .rposition(|&b| b == b'/')
        .map_or(0, |i| i + 1);
    first..last + 1
}

// Darwin returns argc, the executable path, NUL padding, then exactly
// argc NUL-terminated arguments. Empty arguments count. Splitting the
// entire response and discarding empties can pull in environment entries.
fn command(bytes: &mut [u8]) -> Option<Program> {
    let argc = usize::try_from(i32::from_ne_bytes(bytes.get(..4)?.try_into().ok()?)).ok()?;
    let path_end = 4 + bytes[4..].iter().position(|&b| b == 0)?;
    let mut start = path_end + bytes[path_end..].iter().position(|&b| b != 0)?;
    if argc == 0 || argc > bytes.len() - start {
        return None;
    }
    let mut result = Program::default();
    let mut wrapper = false;
    for index in 0..argc {
        let end = start + bytes[start..].iter().position(|&b| b == 0)?;
        let name = basename(&bytes[start..end]);
        let source = start + name.start..start + name.end;
        if index == 0 || (index == 1 && wrapper) {
            let word = &bytes[source.clone()];
            result.agent = agent(word);
            wrapper = result.agent == 0 && launcher(word);
        }
        if index != 0 {
            bytes[result.length] = b' ';
            result.length += 1;
        }
        bytes.copy_within(source, result.length);
        result.length += name.len();
        start = end + 1;
    }
    Some(result)
}

/// # Safety
/// Supply an exclusive kernel response of count initialized bytes. Only
/// the returned prefix is a display string. Discard the rest immediately.
#[no_mangle]
pub unsafe extern "C" fn phantom_program(bytes: *mut u8, count: usize) -> Program {
    command(unsafe { crate::write(bytes, count) }).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "C" fn echo(fd: i32) -> i32 {
        fd
    }

    fn poll(
        watch: &mut Watch,
        reported: i32,
        time: f64,
        periodic: bool,
        missing: bool,
    ) -> Foreground {
        unsafe { phantom_watch(watch, 10, reported, time, u8::from(periodic), missing, echo) }
    }

    #[test]
    fn watched_job_backs_off_only_while_detached_and_events_still_win() {
        let mut w = Watch::default();
        poll(&mut w, 25, 1., false, false);
        assert_eq!(unsafe { phantom_watch_delay(&w, 1., true, true) }, 1.);
        poll(&mut w, 25, 2., true, false);
        assert_eq!(unsafe { phantom_watch_delay(&w, 2., true, true) }, 4.);
        assert_eq!(unsafe { phantom_watch_delay(&w, 2., false, true) }, 1.);
        assert_eq!(unsafe { phantom_watch_delay(&w, 2., true, false) }, 1.);
        let skipped = unsafe { phantom_watch(&mut w, 10, 10, 3., EXIT_WATCHED_CLOCK, false, echo) };
        assert_eq!(skipped.group, 25);
        let resumed = unsafe { phantom_watch(&mut w, 10, 10, 6., EXIT_WATCHED_CLOCK, false, echo) };
        assert!(resumed.command && resumed.directory);
        poll(&mut w, 25, 7., false, false);
        poll(&mut w, 25, 8., true, false);
        let exit = poll(&mut w, 10, 8.01, false, false);
        assert!(exit.command && exit.directory);
        assert_eq!(unsafe { phantom_watch_delay(&w, 8.01, true, true) }, 1.);
    }

    #[test]
    fn parked_prompts_skip_only_redundant_directory_reads() {
        let mut watch = Watch::default();
        let mut sample = |group, time, source| unsafe {
            phantom_watch(&mut watch, 10, group, time, source, false, echo)
        };
        assert!(sample(10, 1., PARKED_CLOCK).directory);
        assert!(!sample(10, 2., PARKED_CLOCK).directory);
        assert!(sample(10, 5., PARKED_CLOCK).directory);
        assert!(sample(25, 6., PARKED_CLOCK).command);
        assert!(sample(10, 7., PARKED_CLOCK).directory);
        assert!(sample(10, 8., CLOCK).directory);
        assert!(sample(10, 8.01, 0).directory);
    }

    #[test]
    fn progress_reuses_the_group_but_events_and_replacements_preempt_it() {
        let mut watch = Watch::default();
        assert!(poll(&mut watch, 25, 1., false, false).command);
        let progress = unsafe { phantom_watch(&mut watch, 10, 99, 1.1, PROGRESS, false, echo) };
        assert_eq!(progress.group, 25);
        assert!(!progress.command && !progress.directory);
        assert!(poll(&mut watch, 99, 1.11, false, false).command);
        let later = unsafe { phantom_watch(&mut watch, 10, 10, 1.5, PROGRESS, false, echo) };
        assert!(later.command && later.group == 0);
    }

    #[test]
    fn title_events_preempt_the_timer_without_losing_a_child_on_query_failure() {
        let mut w = Watch::default();
        assert!(poll(&mut w, 10, 0., true, false).directory);
        let started = poll(&mut w, 20, 0.1, false, false);
        assert!(started.command && started.directory && started.group == 20);
        let skipped = poll(&mut w, 10, 0.2, true, false);
        assert_eq!(skipped.group, 20);
        assert!(!skipped.directory && !skipped.command);
        assert_eq!(poll(&mut w, -1, 1., true, false), skipped);
        assert_eq!(poll(&mut w, 20, 2., true, false), skipped);
        let finished = poll(&mut w, 10, 2.1, false, false);
        assert!(finished.command && finished.directory && finished.group == 0);
        let prompt = poll(&mut w, 10, 3., true, false);
        assert!(!prompt.command && prompt.directory);
    }

    #[test]
    fn a_late_argument_list_only_gets_one_retry_for_each_job() {
        let mut w = Watch::default();
        assert!(poll(&mut w, 25, 1., false, false).command);
        for i in 1..100 {
            assert!(!poll(&mut w, 25, 1. + i as f64 / 100., false, true).command);
        }
        let retry = poll(&mut w, 25, 2., true, true);
        assert!(retry.command && !retry.directory);
        assert!(!poll(&mut w, 25, 3., true, true).command);
        assert!(poll(&mut w, 26, 4., true, true).command);
        assert!(!poll(&mut w, 26, 5., true, false).command);
        // The same group number after shell replacement must still refresh.
        let replacement = unsafe { phantom_watch(&mut w, 11, 26, 5.1, CLOCK, false, echo) };
        assert!(replacement.command && replacement.directory);
    }

    #[test]
    fn only_complete_argv_is_published() {
        let mut bytes = 4_i32.to_ne_bytes().to_vec();
        bytes.extend_from_slice(b"/bin/test\0\0/bin/node\0/usr/lib/codex.js\0\0/tmp/\xff/\0");
        for n in 0..bytes.len() {
            assert_eq!(command(&mut bytes[..n].to_vec()), None);
        }
        bytes.extend_from_slice(b"YAB_PRIVATE=1\0");
        let parsed = unsafe { phantom_program(bytes.as_mut_ptr(), bytes.len()) };
        assert_eq!(&bytes[..parsed.length], b"node codex.js  \xff");
        assert_eq!(parsed.agent, 2);
        assert_eq!(
            unsafe { phantom_program(std::ptr::null_mut(), 0) },
            Program::default()
        );
    }

    #[test]
    fn wrappers_paths_and_unknown_programs() {
        for (words, expected, id) in [
            ("CLAUDE\0/run/\0", "CLAUDE run", 1),
            ("node\0/usr/bin/gemini.mjs\0", "node gemini.mjs", 3),
            ("python\0/.codex\0", "python .codex", 0),
            ("/home/u/.local/bin/agy\0resume\0", "agy resume", 4),
            ("node\0/opt/AGY.js\0", "node AGY.js", 4),
            ("antigravity\0-p\0", "antigravity -p", 4),
            ("npx\0@anthropic-ai/claude-code\0", "npx claude-code", 1),
            ("npx\0@openai/codex\0", "npx codex", 2),
            ("cat\0/opt/codex.js\0", "cat codex.js", 0),
            ("echo\0agy\0", "echo agy", 0),
            ("node\0codex.md\0", "node codex.md", 0),
            ("cd\0///\0", "cd /", 0),
            ("echo\0/tmp/東京\0", "echo 東京", 0),
        ] {
            let mut bytes = 2_i32.to_ne_bytes().to_vec();
            bytes.extend_from_slice(b"path\0\0");
            bytes.extend_from_slice(words.as_bytes());
            let parsed = command(&mut bytes).unwrap();
            assert_eq!(&bytes[..parsed.length], expected.as_bytes());
            assert_eq!(parsed.agent, id);
        }
    }
}
