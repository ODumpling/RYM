//! Talks to a helper process, one request and one reply at a time. What they say is in the `protocol.rs`
//! of each helper.

use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// How long the helper may take to react to a cancellation before RYM ends it.
const PATIENCE: Duration = Duration::from_secs(2);

/// How often to check for a cancellation.
const CHECK: Duration = Duration::from_millis(10);

/// Dropping it ends the process, which frees the memory.
pub struct Process<Reply> {
    child: Child,
    input: ChildStdin,
    replies: Receiver<Reply>,
}

/// Why there is no reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interrupted {
    Cancelled,
    TimedOut,
    /// The process ended or did not answer. It is of no further use.
    Stopped,
}

/// The helper with this name, which is next to the app.
#[allow(dead_code)] // The tests compile this file too, and get the path from Cargo.
pub fn program(name: &str) -> io::Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name(name))
}

impl<Reply: DeserializeOwned + Send + 'static> Process<Reply> {
    pub fn start(program: &Path) -> Result<Self, Interrupted> {
        let mut child = Command::new(program)
            // Without the settings for ggml that a terminal may have.
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| Interrupted::Stopped)?;
        let input = child.stdin.take().expect("it is piped");
        let output = child.stdout.take().expect("it is piped");
        let (sender, replies) = channel();
        thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                let Ok(reply) = serde_json::from_str(&line) else {
                    break;
                };
                if sender.send(reply).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            input,
            replies,
        })
    }
}

impl<Reply> Process<Reply> {
    /// Sends `request` with the bytes that belong to it, and waits for the reply. `cancel` is the request
    /// that ends this one early. Without it, only the end of the process does.
    pub fn ask<Request: Serialize>(
        &mut self,
        request: &Request,
        bytes: &[u8],
        cancel: Option<&Request>,
        timeout: Duration,
        cancelled: impl Fn() -> bool,
    ) -> Result<Reply, Interrupted> {
        self.send(request, bytes)?;
        let deadline = Instant::now() + timeout;
        let reason = loop {
            match self.replies.recv_timeout(CHECK) {
                Ok(reply) => return Ok(reply),
                Err(RecvTimeoutError::Disconnected) => return Err(self.stop()),
                Err(RecvTimeoutError::Timeout) if cancelled() => break Interrupted::Cancelled,
                Err(RecvTimeoutError::Timeout) if Instant::now() > deadline => {
                    break Interrupted::TimedOut;
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        // Its one reply must arrive, or it would look like the reply to the next request.
        let ended = cancel.is_some_and(|cancel| {
            self.send(cancel, &[]).is_ok() && self.replies.recv_timeout(PATIENCE).is_ok()
        });
        if !ended {
            self.stop();
        }
        Err(reason)
    }

    fn send(&mut self, request: &impl Serialize, bytes: &[u8]) -> Result<(), Interrupted> {
        let mut line = serde_json::to_vec(request).expect("a request is always valid JSON");
        line.push(b'\n');
        let sent = self.input.write_all(&line);
        let sent = sent.and_then(|()| self.input.write_all(bytes));
        sent.map_err(|_| self.stop())
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn stop(&mut self) -> Interrupted {
        let _ = self.child.kill();
        let _ = self.child.wait();
        Interrupted::Stopped
    }
}

impl<Reply> Drop for Process<Reply> {
    fn drop(&mut self) {
        self.stop();
    }
}
