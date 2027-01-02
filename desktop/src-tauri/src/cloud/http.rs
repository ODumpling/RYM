//! One HTTPS request at a time, with the certificates and the proxy that the system uses.
//!
//! It keeps nothing on the disk, follows no redirect, sends nothing twice and logs nothing.

use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use crate::platform::http::Request;

/// How soon a cancelled request ends.
const PATIENCE: Duration = Duration::from_millis(20);

pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Without a detail, because the error of the system can hold the URL and more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Cancelled,
    TimedOut,
    /// There was no connection, so nothing was sent.
    Unreachable,
    /// The certificate is not one that the system trusts for this host.
    Insecure,
    /// The connection broke. The server can have received the request.
    Broken,
}

/// Sends a `POST` with the JSON, or a `GET` without one, if `may_send` says so when all is ready. It
/// waits until there is a reply, but not longer than `patience` and not after `cancelled`.
pub fn send(
    url: &str,
    headers: &[(&str, &str)],
    json: Option<Vec<u8>>,
    patience: Duration,
    may_send: impl FnOnce() -> bool,
    cancelled: impl Fn() -> bool,
) -> Result<Reply, Failure> {
    let deadline = Instant::now() + patience;
    let (done, reply) = channel();
    // Dropping it closes the connection.
    let mut request =
        Request::new(url, headers, json, patience, done).ok_or(Failure::Unreachable)?;
    // The first request of an app can take the system tens of milliseconds to prepare.
    if !may_send() || cancelled() {
        return Err(Failure::Cancelled);
    }
    request.start();
    loop {
        match reply.recv_timeout(PATIENCE) {
            Ok(reply) => return reply,
            Err(RecvTimeoutError::Disconnected) => return Err(Failure::Broken),
            Err(RecvTimeoutError::Timeout) if cancelled() => return Err(Failure::Cancelled),
            Err(RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                return Err(Failure::TimedOut);
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}
