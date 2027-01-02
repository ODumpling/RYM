//! The socket on macOS and Linux.

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions, TryLockError};
use std::io::{self, ErrorKind};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::SocketAddr;
pub use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::time::SystemTime;

/// The system has a small limit, 103 bytes on macOS.
pub fn check_length(path: &Path) -> io::Result<()> {
    SocketAddr::from_pathname(path)
        .map(|_| ())
        .map_err(|_| super::too_long())
}

/// Makes the folder private and locks it. The system releases the lock if the app crashes.
pub fn claim(folder: &Path) -> io::Result<File> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(folder)?;
    if file.metadata()?.uid() != own_uid() {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "the folder of the socket belongs to another user",
        ));
    }
    file.set_permissions(Permissions::from_mode(0o700))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(super::in_use()),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// Call it with the folder claimed. Then a socket that is there is one that a crash left.
pub fn listen(path: &Path) -> io::Result<UnixListener> {
    match fs::symlink_metadata(path) {
        Ok(file) if file.file_type().is_socket() => fs::remove_file(path)?,
        Ok(_) => return Err(super::in_the_way()),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, Permissions::from_mode(0o600))?;
    // A client can be gone between `wait` and `accept`.
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// Tells a file from one that takes its place later, which can get the same number.
pub type Identity = (u64, u64, Option<SystemTime>);

pub fn identity(path: &Path) -> io::Result<Identity> {
    fs::symlink_metadata(path).map(|file| (file.dev(), file.ino(), file.created().ok()))
}

/// Unlike the standard library, this does not wait if too many others do. That is `WouldBlock`.
pub fn connect(path: &Path) -> io::Result<UnixStream> {
    check_length(path)?;
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (to, from) in address.sun_path.iter_mut().zip(path.as_os_str().as_bytes()) {
        *to = *from as libc::c_char;
    }
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let stream = unsafe { UnixStream::from_raw_fd(fd) };
    stream.set_nonblocking(true)?;
    let size = size_of_val(&address) as libc::socklen_t;
    if unsafe { libc::connect(fd, (&raw const address).cast(), size) } != 0 {
        return Err(io::Error::last_os_error());
    }
    stream.set_nonblocking(false)?;
    Ok(stream)
}

/// Waits for a client. `false` once the other end of `stop` is closed.
pub fn wait(listener: &UnixListener, stop: &UnixStream) -> bool {
    let poll = |fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let mut fds = [poll(listener.as_raw_fd()), poll(stop.as_raw_fd())];
    unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
    fds[1].revents == 0
}

pub fn same_user(stream: &UnixStream) -> bool {
    is_user(stream, own_uid())
}

fn is_user(stream: &UnixStream, uid: libc::uid_t) -> bool {
    peer_uid(stream).is_ok_and(|peer| peer == uid)
}

fn own_uid() -> libc::uid_t {
    unsafe { libc::geteuid() }
}

#[cfg(target_os = "linux")]
fn peer_uid(stream: &UnixStream) -> io::Result<libc::uid_t> {
    let mut peer = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut size = size_of::<libc::ucred>() as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut peer).cast(),
            &mut size,
        )
    };
    if result == 0 {
        Ok(peer.uid)
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "linux"))]
fn peer_uid(stream: &UnixStream) -> io::Result<libc::uid_t> {
    let (mut uid, mut gid) = (0, 0);
    if unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } == 0 {
        Ok(uid)
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Fills `bytes` with what nobody can guess.
pub fn random(bytes: &mut [u8]) -> io::Result<()> {
    if unsafe { libc::getentropy(bytes.as_mut_ptr().cast(), bytes.len()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_user_on_the_other_side() {
        let (one, _other) = UnixStream::pair().unwrap();
        assert!(same_user(&one));
        assert!(!is_user(&one, own_uid() + 1));
    }
}
