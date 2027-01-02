//! The flags of stdout belong to the parent too, so this does not change them. Instead it writes at most
//! `PIPE_BUF` bytes at once, and only after `poll`: a pipe or a socket then takes them without
//! waiting, if nobody else writes to it. A file always does.

use std::fs::File;
use std::io::{self, ErrorKind, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::time::Instant;

pub fn stdout() -> io::Result<File> {
    Ok(io::stdout().as_fd().try_clone_to_owned()?.into())
}

/// Waits until something can be written.
pub fn wait(file: &File) {
    is_ready(file, None);
}

/// Writes the start of `bytes`. `WouldBlock` if that is not possible until then.
pub fn write(mut file: &File, bytes: &[u8], until: Instant) -> io::Result<usize> {
    while is_ready(file, Some(until)) {
        match file.write(&bytes[..bytes.len().min(libc::PIPE_BUF)]) {
            Err(error)
                if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) =>
            {
                if Instant::now() >= until {
                    break;
                }
            }
            written => return written,
        }
    }
    Err(ErrorKind::WouldBlock.into())
}

/// `false` if the time is up. After an error, the next write says what it is.
fn is_ready(file: &File, until: Option<Instant>) -> bool {
    let mut fd = libc::pollfd {
        fd: file.as_raw_fd(),
        events: libc::POLLOUT,
        revents: 0,
    };
    loop {
        let left = until.map(|until| until.saturating_duration_since(Instant::now()));
        let timeout = left.map_or(-1, |left| left.as_millis() as libc::c_int);
        let ready = unsafe { libc::poll(&mut fd, 1, timeout) };
        if ready >= 0 || io::Error::last_os_error().kind() != ErrorKind::Interrupted {
            return ready != 0;
        }
    }
}
