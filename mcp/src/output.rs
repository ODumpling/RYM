//! Stdout, which the client may not read for a while.

#[cfg_attr(unix, path = "output/unix.rs")]
#[cfg_attr(windows, path = "output/windows.rs")]
mod system;

use std::fs::File;
use std::io::{self, ErrorKind};
use std::time::{Duration, Instant};

pub struct Output {
    file: File,
    /// For the client to take a message that has started.
    limit: Duration,
}

impl Output {
    pub fn stdout(limit: Duration) -> io::Result<Self> {
        let file = system::stdout()?;
        Ok(Self { file, limit })
    }

    /// Waits until the client has read enough for a message to start.
    pub fn wait(&self) {
        system::wait(&self.file);
    }

    /// Starts the message only if that is possible right now, and then finishes it. `false` if
    /// nothing was written.
    pub fn write_now(&mut self, message: &[u8]) -> io::Result<bool> {
        let (now, mut rest) = (Instant::now(), message);
        let mut until = now;
        while !rest.is_empty() {
            match system::write(&self.file, rest, until) {
                Ok(count) => rest = &rest[count..],
                Err(error) if error.kind() != ErrorKind::WouldBlock => return Err(error),
                Err(_) if rest.len() == message.len() => return Ok(false),
                Err(_) => return Err(ErrorKind::TimedOut.into()),
            }
            until = now + self.limit;
        }
        Ok(true)
    }

    pub fn write(&mut self, message: &[u8]) -> io::Result<()> {
        while !self.write_now(message)? {
            self.wait();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, pipe};

    use super::*;

    /// A client that reads some, and then nothing more.
    fn stalls(mut reader: impl Read, writer: File) {
        let mut output = Output {
            file: writer,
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
        #[cfg(unix)]
        stalls(reader, std::os::fd::OwnedFd::from(writer).into());
        #[cfg(windows)]
        stalls(
            reader,
            std::os::windows::io::OwnedHandle::from(writer).into(),
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_socket_does_not_wait_for_ever_either() {
        let (reader, writer) = std::os::unix::net::UnixStream::pair().unwrap();
        stalls(reader, std::os::fd::OwnedFd::from(writer).into());
    }
}
