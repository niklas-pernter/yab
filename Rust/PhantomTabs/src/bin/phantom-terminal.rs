//! One local PTY owner per live non-private Phantom tab. No login item,
//! network service, shell input protocol or transcript file.
#[path = "../shell/replay.rs"]
mod replay;

#[cfg(target_os = "macos")]
#[path = "../shell/service.rs"]
mod service;

#[cfg(target_os = "macos")]
fn main() -> std::io::Result<()> {
    service::run()
}

#[cfg(not(target_os = "macos"))]
fn main() {}
