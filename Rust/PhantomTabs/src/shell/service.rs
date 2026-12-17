use super::replay::Replay;
use std::ffi::{c_char, CString};
use std::fs;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[link(name = "phantom_pty", kind = "static")]
extern "C" {
    fn phantom_pty_peer(socket: i32) -> i32;
    fn phantom_pty_start(
        master: *mut i32,
        shell: *const c_char,
        name: *const c_char,
        rows: u16,
        cols: u16,
    ) -> i32;
    fn phantom_pty_watch(pid: i32) -> i32;
    fn phantom_pty_send(socket: i32, master: i32, shell: i32) -> i32;
    fn phantom_pty_wait(
        listener: i32,
        master: i32,
        watcher: i32,
        client: i32,
        pending: i32,
        timeout: i32,
    ) -> i32;
    fn phantom_pty_finish(master: i32, pid: i32);
}

struct Endpoint(PathBuf, u64);

impl Drop for Endpoint {
    fn drop(&mut self) {
        if fs::symlink_metadata(&self.0).is_ok_and(|info| info.ino() == self.1) {
            let _ = fs::remove_file(&self.0);
        }
    }
}

struct Shell {
    master: fs::File,
    pid: i32,
}

impl Drop for Shell {
    fn drop(&mut self) {
        unsafe { phantom_pty_finish(self.master.as_raw_fd(), self.pid) };
    }
}

const DETACHED: Duration = Duration::from_secs(24 * 60 * 60);

fn request(listener: &UnixListener) -> Option<(UnixStream, u8)> {
    let (mut stream, _) = listener.accept().ok()?;
    if unsafe { phantom_pty_peer(stream.as_raw_fd()) } == 0 {
        return None;
    }
    stream
        .set_read_timeout(Some(Duration::from_millis(250)))
        .ok()?;
    let mut op = [0];
    stream.read_exact(&mut op).ok()?;
    stream.set_nonblocking(true).ok()?;
    Some((stream, op[0]))
}

pub fn run() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let path = args.next().ok_or(io::ErrorKind::InvalidInput)?;
    let basename = Path::new(&path)
        .file_name()
        .ok_or(io::ErrorKind::InvalidInput)?;
    let name = CString::new([b"-", basename.as_bytes()].concat())?;
    let shell = CString::new(path.as_bytes())?;
    let mut dimension = || {
        args.next()
            .and_then(|arg| arg.to_str()?.parse::<u16>().ok())
            .filter(|&n| n != 0)
            .ok_or(io::ErrorKind::InvalidInput)
    };
    let (rows, cols) = (dimension()?, dimension()?);
    std::env::set_current_dir(args.next().ok_or(io::ErrorKind::InvalidInput)?)?;
    // The only launch interface is an inherited listening socket.
    let listener = unsafe { UnixListener::from_raw_fd(0) };
    let address = listener.local_addr()?;
    let path = address.as_pathname().ok_or(io::ErrorKind::InvalidInput)?;
    let cleanup = Endpoint(path.to_owned(), fs::symlink_metadata(path)?.ino());
    listener.set_nonblocking(true)?;
    // Wait for a real attachment before running any login scripts. Initial
    // terminal capability queries must go to the live parser, never replay.
    if unsafe { phantom_pty_wait(0, -1, -1, -1, 0, 5000) } != 1 {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let Some((first, b'A')) = request(&listener) else {
        return Ok(());
    };
    let mut master = -1;
    let pid = unsafe { phantom_pty_start(&mut master, shell.as_ptr(), name.as_ptr(), rows, cols) };
    if pid <= 0 {
        return Err(io::Error::last_os_error());
    }
    let mut job = Shell {
        master: unsafe { fs::File::from_raw_fd(master) },
        pid,
    };
    let watch = unsafe { phantom_pty_watch(pid) };
    if watch < 0 {
        return Err(io::Error::last_os_error());
    }
    let _watch = unsafe { OwnedFd::from_raw_fd(watch) };
    let mut history = Replay::default();
    let mut buffer = [0; 32 * 1024];
    let mut pending = Vec::new();
    let mut sent = 0;
    if unsafe { phantom_pty_send(first.as_raw_fd(), master, pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut client = Some(first);
    let mut deadline = Instant::now() + DETACHED;

    loop {
        let timeout = if client.is_some() {
            -1
        } else {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            remaining.as_millis() as i32
        };
        let fd = client.as_ref().map_or(-1, AsRawFd::as_raw_fd);
        // While connected, backpressure the PTY behind at most one batch.
        // While detached, keep draining it even if nobody opens the tab.
        let flags = unsafe {
            phantom_pty_wait(0, master, watch, fd, (sent < pending.len()) as i32, timeout)
        };
        if flags < 0 {
            return Err(io::Error::last_os_error());
        }
        if flags & 4 != 0 {
            break;
        }
        if flags & 8 != 0 {
            let mut op = [0];
            if client.as_mut().unwrap().read(&mut op).ok() == Some(1) && op == *b"S" {
                break;
            }
            client = None;
            pending.clear();
            sent = 0;
            deadline = Instant::now() + DETACHED;
        }
        if flags & 1 != 0 {
            let Some((mut stream, op)) = request(&listener) else {
                continue;
            };
            if client.is_none() {
                if op == b'S' {
                    break;
                }
                if matches!(op, b'A' | b'R') {
                    let replay = history.snapshot();
                    // The browser still renders this prefix. Its link observer
                    // must not perform actions again when a tab reconnects.
                    if op == b'R'
                        && stream
                            .write_all(&(replay.len() as u32).to_be_bytes())
                            .is_err()
                    {
                        continue;
                    }
                    if unsafe { phantom_pty_send(stream.as_raw_fd(), master, pid) } == 0 {
                        continue;
                    }
                    pending = replay;
                    sent = 0;
                    client = Some(stream);
                }
            }
        }
        if flags & 2 != 0 && sent == pending.len() {
            let n = match job.master.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                    ) =>
                {
                    continue
                }
                Err(_) => break,
            };
            history.record(&buffer[..n]);
            if client.is_some() {
                pending.clear();
                pending.extend_from_slice(&buffer[..n]);
                sent = 0;
            }
        }
        if sent < pending.len() {
            let stream = client.as_mut().unwrap();
            match stream.write(&pending[sent..]) {
                Ok(n) if n > 0 => {
                    sent += n;
                    if sent == pending.len() && pending.capacity() > buffer.len() {
                        pending = Vec::new();
                        sent = 0;
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) => {}
                _ => {
                    // A close can race the last prompt's write. Consume
                    // any stop byte before treating the error as detach.
                    let mut op = [0];
                    if stream.read(&mut op).ok() == Some(1) && op == *b"S" {
                        break;
                    }
                    client = None;
                    pending.clear();
                    sent = 0;
                    deadline = Instant::now() + DETACHED;
                }
            }
        }
    }
    drop(cleanup);
    Ok(())
}
