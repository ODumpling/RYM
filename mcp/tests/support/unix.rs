use std::fs;
use std::io::PipeWriter;
use std::os::fd::AsRawFd;
pub use std::os::unix::fs::symlink as link_folder;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
pub use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Child;

/// Without the zero at its end.
pub const LONGEST_PATH: usize = if cfg!(target_os = "macos") { 103 } else { 107 };

/// Not the temporary folder of macOS, whose path is too long for a socket.
pub fn temporary() -> PathBuf {
    "/tmp".into()
}

pub fn freeze(child: &Child) {
    signal(child, libc::SIGSTOP);
}

pub fn thaw(child: &Child) {
    signal(child, libc::SIGCONT);
}

fn signal(child: &Child, signal: i32) {
    assert_eq!(unsafe { libc::kill(child.id() as i32, signal) }, 0);
}

pub fn set_waiting(writer: &PipeWriter, waits: bool) {
    let flags = if waits { 0 } else { libc::O_NONBLOCK };
    let result = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_SETFL, flags) };
    assert_eq!(result, 0);
}

pub fn is_waiting(writer: &PipeWriter) -> bool {
    unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_GETFL) & libc::O_NONBLOCK == 0 }
}

/// Lets only one client wait.
pub fn shorten_queue(listener: &UnixListener) {
    assert_eq!(unsafe { libc::listen(listener.as_raw_fd(), 1) }, 0);
}

pub fn open_to_others(folder: &Path) {
    fs::set_permissions(folder, PermissionsExt::from_mode(0o777)).unwrap();
}

pub fn assert_private(folder: &Path, socket: &Path) {
    let mode = |path| fs::metadata(path).unwrap().mode() & 0o777;
    assert_eq!(mode(folder), 0o700);
    assert_eq!(mode(socket), 0o600);
}
