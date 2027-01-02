//! Stdout, which the client may not read for a while.
//!
//! Its flags belong to the parent too, so this does not change them. Instead it writes at most
//! `PIPE_BUF` bytes at once, and only after `poll`: a pipe or a socket then takes them without
//! waiting, if nobody else writes to it. A file always does.

use std::fs::File;
use std::io::{self, ErrorKind, Write, stdout};
use std::os::fd::{AsFd, AsRawFd};
use std::time::{Duration, Instant};

pub struct Output {
    file: File,
    /// For the client to take a message that has started.
    limit: Duration,
}

impl Output {
    pub fn stdout(limit: Duration) -> io::Result<Self> {
        let file = stdout().as_fd().try_clone_to_owned()?.into();
        Ok(Self { file, limit })
    }

    /// Waits until the client has read enough for a message to start.
    pub fn wait(&self) {
        self.is_ready(None);
    }

    /// Starts the message only if that is possible right now, and then finishes it. `false` if
    /// nothing was written.
    pub fn write_now(&mut self, message: &[u8]) -> io::Result<bool> {
        if !self.is_ready(Some(Instant::now())) {
            return Ok(false);
        }
        let until = Instant::now() + self.limit;
        let mut rest = message;
        loop {
            match self.file.write(&rest[..rest.len().min(libc::PIPE_BUF)]) {
                Ok(count) => rest = &rest[count..],
                Err(error)
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) =>
                {
                    if rest.len() == message.len() {
                        return Ok(false);
                    }
                }
                Err(error) => return Err(error),
            }
            if rest.is_empty() {
                return Ok(true);
            }
            if !self.is_ready(Some(until)) {
                return Err(ErrorKind::TimedOut.into());
            }
        }
    }

    pub fn write(&mut self, message: &[u8]) -> io::Result<()> {
        while !self.write_now(message)? {
            self.wait();
        }
        Ok(())
    }

    /// `false` if the time is up. After an error, the next write says what it is.
    fn is_ready(&self, until: Option<Instant>) -> bool {
        let mut fd = libc::pollfd {
            fd: self.file.as_raw_fd(),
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
}

#[cfg(test)]
mod tests {
    use std::io::{Read, pipe};
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;

    use super::*;

    /// A client that reads some, and then nothing more.
    fn stalls(mut reader: impl Read, writer: OwnedFd) {
        let mut output = Output {
            file: writer.into(),
            limit: Duration::from_millis(100),
        };
        let message = [7; 1 << 20];
        let error = output.write_now(&message).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::TimedOut);
        // It is full now, so nothing can start.
        assert!(!output.write_now(&message).unwrap());
        reader.read_exact(&mut [0; 4096]).unwrap();
    }

    #[test]
    fn a_message_that_has_started_does_not_wait_for_ever() {
        let (reader, writer) = pipe().unwrap();
        stalls(reader, writer.into());
        let (reader, writer) = UnixStream::pair().unwrap();
        stalls(reader, writer.into());
    }
}
