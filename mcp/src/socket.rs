//! The socket between the app and `rym-mcp`: only for the same user, and never waits for long.

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions, TryLockError};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

pub fn folder(data_dir: &Path) -> PathBuf {
    data_dir.join("mcp")
}

pub fn path(data_dir: &Path) -> PathBuf {
    folder(data_dir).join("socket")
}

/// The system has a small limit, 103 bytes on macOS.
pub fn check_length(path: &Path) -> io::Result<()> {
    let error = "the path of RYM's data folder is too long for sharing";
    SocketAddr::from_pathname(path)
        .map(|_| ())
        .map_err(|_| io::Error::new(ErrorKind::InvalidFilename, error))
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
        Err(TryLockError::WouldBlock) => Err(io::Error::new(
            ErrorKind::AddrInUse,
            "another RYM is sharing already",
        )),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// Call it with the folder claimed. Then a socket that is there is one that a crash left.
pub fn listen(path: &Path) -> io::Result<UnixListener> {
    match fs::symlink_metadata(path) {
        Ok(file) if file.file_type().is_socket() => fs::remove_file(path)?,
        Ok(_) => {
            return Err(io::Error::new(
                ErrorKind::AlreadyExists,
                "a file is in the place of the socket",
            ));
        }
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

/// Reads one line of at most `limit` bytes, and nothing may follow it.
pub fn receive(mut stream: &UnixStream, limit: usize, until: Instant) -> io::Result<Vec<u8>> {
    let mut line = Vec::new();
    let mut buffer = [0; 8192];
    while line.last() != Some(&b'\n') {
        stream.set_read_timeout(Some(left(until)?))?;
        match stream.read(&mut buffer) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(count) => line.extend_from_slice(&buffer[..count]),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
        if line.len() > limit {
            return Err(ErrorKind::InvalidData.into());
        }
    }
    Ok(line)
}

pub fn send(mut stream: &UnixStream, mut bytes: &[u8], until: Instant) -> io::Result<()> {
    while !bytes.is_empty() {
        stream.set_write_timeout(Some(left(until)?))?;
        match stream.write(bytes) {
            Ok(count) => bytes = &bytes[count..],
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Waits until the other side closes the connection.
pub fn closed(mut stream: &UnixStream, until: Instant) {
    if let Ok(left) = left(until)
        && stream.set_read_timeout(Some(left)).is_ok()
    {
        let _ = stream.read(&mut [0]);
    }
}

/// Whether the other side still sends, although it has nothing to say.
pub fn is_open(mut stream: &UnixStream) -> bool {
    stream.set_nonblocking(true).is_ok()
        && matches!(stream.read(&mut [0]), Err(error) if error.kind() == ErrorKind::WouldBlock)
}

fn left(until: Instant) -> io::Result<Duration> {
    let left = until.saturating_duration_since(Instant::now());
    // A timeout of zero is an error.
    if left.is_zero() {
        Err(ErrorKind::TimedOut.into())
    } else {
        Ok(left)
    }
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
