//! Stdout, which the client may not read for a while.

use std::fs::File;
use std::io::{self, ErrorKind, Write, stdout};
use std::os::fd::{AsFd, AsRawFd};

pub struct Output(File);

impl Output {
    pub fn stdout() -> io::Result<Self> {
        Ok(Self(stdout().as_fd().try_clone_to_owned()?.into()))
    }

    /// Waits until the client has read enough for a message to start.
    pub fn wait(&self) {
        let mut fd = libc::pollfd {
            fd: self.0.as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        };
        // If this fails, or the client is gone, the next write says so.
        while unsafe { libc::poll(&mut fd, 1, -1) } < 0
            && io::Error::last_os_error().kind() == ErrorKind::Interrupted
        {}
    }

    /// Starts the message only if that is possible right now, and then finishes it. `false` if
    /// nothing was written.
    pub fn write_now(&mut self, message: &[u8]) -> io::Result<bool> {
        // Others can have this pipe too, so only for this one write.
        self.block(false)?;
        let written = self.0.write(message);
        self.block(true)?;
        match written {
            Ok(count) => self.write(&message[count..]).map(|()| true),
            Err(error) if error.kind() == ErrorKind::WouldBlock => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub fn write(&mut self, message: &[u8]) -> io::Result<()> {
        self.0.write_all(message)
    }

    fn block(&self, on: bool) -> io::Result<()> {
        let fd = self.0.as_raw_fd();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        let flags = if on {
            flags & !libc::O_NONBLOCK
        } else {
            flags | libc::O_NONBLOCK
        };
        if unsafe { libc::fcntl(fd, libc::F_SETFL, flags) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}
