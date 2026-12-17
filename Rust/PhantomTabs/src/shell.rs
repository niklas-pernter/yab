//! Local, per-user terminal connections. The browser chooses the endpoint
//! from its profile and local tab ID. A page never supplies a path or command.
use std::ffi::{c_char, CStr, CString, OsStr};
use std::fs::{self, DirBuilder, File};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, IntoRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[link(name = "phantom_pty", kind = "static")]
extern "C" {
    fn geteuid() -> u32;
    fn phantom_pty_spawn(
        listener: i32,
        argv: *const *const c_char,
        env: *const *const c_char,
        pid: *mut i32,
    ) -> i32;
    fn phantom_pty_reap(pid: i32);
    fn phantom_pty_peer(socket: i32) -> i32;
    fn phantom_pty_receive(socket: i32, shell: *mut i32) -> i32;
}

#[repr(C)]
pub struct Shell {
    pub pid: i32,
    pub master: i32,
    pub output: i32,
    pub replay: usize,
}

fn endpoint(key: &[u8], create: bool) -> io::Result<PathBuf> {
    if key.len() != 64 || !key.iter().all(u8::is_ascii_hexdigit) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let uid = unsafe { geteuid() };
    let dir = PathBuf::from(format!("/private/tmp/yab-pty-{uid}"));
    if create {
        match DirBuilder::new().mode(0o700).create(&dir) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
    }
    let info = dir.symlink_metadata()?;
    if !info.is_dir() || info.uid() != uid || info.mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(dir.join(OsStr::from_bytes(key)))
}

fn connect(path: &Path) -> io::Result<UnixStream> {
    let stream = UnixStream::connect(path)?;
    if unsafe { phantom_pty_peer(stream.as_raw_fd()) } == 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(1)))?;
    Ok(stream)
}

struct Launch<'a> {
    helper: &'a OsStr,
    shell: &'a OsStr,
    home: &'a OsStr,
    environment: &'a [u8],
    rows: u16,
    cols: u16,
}

fn spawn(listener: &UnixListener, launch: &Launch<'_>) -> io::Result<()> {
    let args = [
        CString::new(launch.helper.as_bytes())?,
        CString::new(launch.shell.as_bytes())?,
        CString::new(launch.rows.to_string())?,
        CString::new(launch.cols.to_string())?,
        CString::new(launch.home.as_bytes())?,
    ];
    let env = launch
        .environment
        .split(|&b| b == 0)
        .filter(|item| item.contains(&b'='))
        .map(CString::new)
        .collect::<Result<Vec<_>, _>>()?;
    let pointers = |items: &[CString]| {
        items
            .iter()
            .map(|s| s.as_ptr())
            .chain(std::iter::once(std::ptr::null()))
            .collect::<Vec<_>>()
    };
    let argv = pointers(&args);
    let envp = pointers(&env);
    let mut pid = 0;
    let error =
        unsafe { phantom_pty_spawn(listener.as_raw_fd(), argv.as_ptr(), envp.as_ptr(), &mut pid) };
    if error != 0 {
        return Err(io::Error::from_raw_os_error(error));
    }
    std::thread::Builder::new()
        .name("phantom-pty-reaper".into())
        .spawn(move || unsafe {
            phantom_pty_reap(pid);
        })?;
    Ok(())
}

fn open(path: &Path, launch: Launch<'_>) -> io::Result<Shell> {
    // Serialize only discovery and creation. A stale socket is recoverable
    // after a helper crash. A busy or unresponsive helper is never replaced.
    let lock = File::open(path.parent().unwrap())?;
    lock.lock()?;
    let mut replay = 0;
    let stream = match connect(path) {
        Ok(mut stream) => {
            // Ask for an attachment with a replay length. Pre-existing
            // helpers close unknown requests, so retry their original
            // attachment protocol without replacing the running shell.
            stream.write_all(b"R")?;
            let mut size = [0; 4];
            match stream.read_exact(&mut size) {
                Ok(()) => {
                    replay = u32::from_be_bytes(size) as usize;
                    stream
                }
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                    let mut legacy = connect(path)?;
                    legacy.write_all(b"A")?;
                    legacy
                }
                Err(e) => return Err(e),
            }
        }
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            if let Ok(meta) = path.symlink_metadata() {
                if !meta.file_type().is_socket() {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                fs::remove_file(path)?;
            }
            // Bind before spawning. There is no polling interval or race to
            // attach to the first shell. The helper inherits just the listener.
            let listener = UnixListener::bind(path)?;
            if let Err(e) = spawn(&listener, &launch) {
                let _ = fs::remove_file(path);
                return Err(e);
            }
            let mut stream = connect(path)?;
            stream.write_all(b"A")?;
            stream
        }
        Err(e) => return Err(e),
    };
    drop(lock);
    let mut pid = 0;
    let master = unsafe { phantom_pty_receive(stream.as_raw_fd(), &mut pid) };
    if master < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Shell {
        pid,
        master,
        output: stream.into_raw_fd(),
        replay,
    })
}

/// Swift lends NUL-terminated paths and a NUL-separated environment for this
/// call. The caller takes both returned descriptors, or neither on failure.
#[no_mangle]
pub unsafe extern "C" fn phantom_shell_open(
    key: *const c_char,
    helper: *const c_char,
    shell: *const c_char,
    home: *const c_char,
    env: *const u8,
    length: usize,
    rows: u16,
    cols: u16,
) -> Shell {
    let failed = Shell {
        pid: 0,
        master: -1,
        output: -1,
        replay: 0,
    };
    if key.is_null() || helper.is_null() || shell.is_null() || home.is_null() || env.is_null() {
        return failed;
    }
    let Ok(path) = endpoint(CStr::from_ptr(key).to_bytes(), true) else {
        return failed;
    };
    open(
        &path,
        Launch {
            helper: OsStr::from_bytes(CStr::from_ptr(helper).to_bytes()),
            shell: OsStr::from_bytes(CStr::from_ptr(shell).to_bytes()),
            home: OsStr::from_bytes(CStr::from_ptr(home).to_bytes()),
            environment: std::slice::from_raw_parts(env, length),
            rows,
            cols,
        },
    )
    .unwrap_or(failed)
}

#[no_mangle]
pub unsafe extern "C" fn phantom_shell_exists(key: *const c_char) -> bool {
    !key.is_null()
        && endpoint(CStr::from_ptr(key).to_bytes(), false)
            .and_then(|path| path.symlink_metadata())
            .is_ok_and(|info| info.file_type().is_socket())
}

/// A restored tab may be closed before its view is mounted. The service
/// refuses this request if another client has already claimed the session.
#[no_mangle]
pub unsafe extern "C" fn phantom_shell_stop(key: *const c_char) {
    if key.is_null() {
        return;
    }
    if let Ok(mut client) =
        endpoint(CStr::from_ptr(key).to_bytes(), false).and_then(|p| connect(&p))
    {
        // Keep our end alive until getpeereid has authenticated it and
        // the service has either honored or refused the request.
        if client.write_all(b"S").is_ok() {
            let _ = client.read(&mut [0]);
        }
    }
}
