#![cfg(target_os = "macos")]
#[path = "../src/shell.rs"]
mod shell;

use std::ffi::CString;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

fn connect(key: &CString) -> shell::Shell {
    let env = b"PATH=/usr/bin:/bin\0TERM=xterm-256color\0HOME=/private/tmp\0";
    let helper = CString::new(env!("CARGO_BIN_EXE_phantom-terminal")).unwrap();
    unsafe {
        shell::phantom_shell_open(
            key.as_ptr(),
            helper.as_ptr(),
            c"/bin/sh".as_ptr(),
            c"/private/tmp".as_ptr(),
            env.as_ptr(),
            env.len(),
            24,
            80,
        )
    }
}

fn attach(key: &CString) -> (i32, File, UnixStream, usize) {
    let session = connect(key);
    assert!(session.pid > 1, "{}", std::io::Error::last_os_error());
    unsafe {
        (
            session.pid,
            File::from_raw_fd(session.master),
            UnixStream::from_raw_fd(session.output),
            session.replay,
        )
    }
}

fn until(stream: &mut UnixStream, marker: &str) -> Vec<u8> {
    let mut result = vec![];
    let mut buf = [0; 4096];
    while !result.windows(marker.len()).any(|s| s == marker.as_bytes()) {
        let n = stream.read(&mut buf).unwrap();
        assert_ne!(n, 0, "unexpected EOF");
        result.extend_from_slice(&buf[..n]);
    }
    result
}

fn unique_key() -> CString {
    let id = format!(
        "{:032x}{:032x}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    CString::new(id).unwrap()
}

#[test]
fn helper_cannot_hold_the_browser_profile_lock() {
    extern "C" {
        fn fcntl(fd: i32, command: i32, ...) -> i32;
    }
    let key = unique_key();
    let path = std::env::temp_dir().join(format!("phantom-lock-{}", key.to_str().unwrap()));
    let lock = File::create_new(&path).unwrap();
    let replacement = File::open(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    lock.lock().unwrap();
    // Reproduce the profile owner's inheritable descriptor. The helper
    // must release it before the first terminal handshake completes.
    const F_SETFD: i32 = 2;
    assert_eq!(unsafe { fcntl(lock.as_raw_fd(), F_SETFD, 0i32) }, 0);
    let (_, _input, mut output, _) = attach(&key);
    drop(lock);
    let result = replacement.try_lock();
    output.write_all(b"S").unwrap();
    result.expect("terminal kept the profile locked");
}

#[test]
fn exit_and_closing_a_dormant_tab_both_release_the_socket() {
    for explicit in [false, true] {
        let key = unique_key();
        let (pid, mut input, mut output, initial) = attach(&key);
        assert_eq!(initial, 0);
        writeln!(input, "echo hello-$$").unwrap();
        until(&mut output, &format!("hello-{pid}"));
        if explicit {
            drop((input, output));
            unsafe { shell::phantom_shell_stop(key.as_ptr()) }
        } else {
            writeln!(input, "exit").unwrap();
        }
        let start = Instant::now();
        while unsafe { shell::phantom_shell_exists(key.as_ptr()) }
            && start.elapsed() < Duration::from_secs(3)
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            !unsafe { shell::phantom_shell_exists(key.as_ptr()) },
            "explicit={explicit}, pid={pid}"
        );
    }
}

#[test]
fn live_pty_replays_detached_output_and_accepts_input_after_reconnect() {
    let key = unique_key();
    let exists = || unsafe { shell::phantom_shell_exists(key.as_ptr()) };
    assert!(!exists());
    let (pid, mut input, mut output, initial) = attach(&key);
    assert_eq!(initial, 0);
    writeln!(input, "stty -echo; v=durable; echo start-$$").unwrap();
    until(&mut output, &format!("start-{pid}"));
    assert_eq!(
        connect(&key).pid,
        0,
        "a second client must not steal a terminal"
    );
    writeln!(
        input,
        "echo live-$$; sleep 0.2; printf '\\033]52;c;YmFk\\007'; echo detached-$$"
    )
    .unwrap();
    until(&mut output, &format!("live-{pid}"));
    drop((input, output));
    std::thread::sleep(Duration::from_millis(450));
    let (same, mut input, mut output, replay) = attach(&key);
    assert_eq!(same, pid);
    let mut bytes = vec![0; replay];
    output.read_exact(&mut bytes).unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains(&format!("detached-{pid}")));
    assert!(!bytes.windows(4).any(|b| b == b"YmFk"));
    writeln!(input, "echo $v-$$").unwrap();
    until(&mut output, &format!("durable-{pid}"));
    output.write_all(b"S").unwrap();
    drop((input, output));
    let start = Instant::now();
    while exists() && start.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!exists());
}
