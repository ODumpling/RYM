//! The socket between the app and `rym-mcp`: only for the same user, and never waits for long.

#[cfg_attr(unix, path = "socket/unix.rs")]
#[cfg_attr(windows, path = "socket/windows.rs")]
mod system;

use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub use self::system::*;

pub fn folder(data_dir: &Path) -> PathBuf {
    data_dir.join("mcp")
}

pub fn path(data_dir: &Path) -> PathBuf {
    folder(data_dir).join("socket")
}

fn too_long() -> io::Error {
    let error = "the path of RYM's data folder is too long for sharing";
    io::Error::new(ErrorKind::InvalidFilename, error)
}

fn in_use() -> io::Error {
    io::Error::new(ErrorKind::AddrInUse, "another RYM is sharing already")
}

fn in_the_way() -> io::Error {
    let error = "a file is in the place of the socket";
    io::Error::new(ErrorKind::AlreadyExists, error)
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
