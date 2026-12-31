//! Runs the helper process that holds a language model.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use super::protocol::{Message, Problem, Reply, Request};

const LOAD_TIMEOUT: Duration = Duration::from_secs(120);

/// How long the helper may take to react to a cancellation before RYM ends it.
const PATIENCE: Duration = Duration::from_secs(2);

/// How often to check for a cancellation.
const CHECK: Duration = Duration::from_millis(10);

/// A process with one loaded model. Dropping it ends the process, which frees the memory.
pub struct Helper {
    process: Child,
    input: ChildStdin,
    replies: Receiver<Reply>,
}

/// Never holds any of the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    Problem(Problem),
    TimedOut,
    /// The process ended or did not answer. It is of no further use.
    Stopped,
}

impl Helper {
    /// Starts `program` and waits until it has loaded the model at `path`.
    pub fn load(
        program: &Path,
        path: &Path,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self, Failure> {
        let mut process = Command::new(program)
            // Without the settings for ggml that a terminal may have.
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| Failure::Stopped)?;
        let input = process.stdin.take().expect("it is piped");
        let output = process.stdout.take().expect("it is piped");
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
        let mut helper = Self {
            process,
            input,
            replies,
        };
        match helper.ask(&Request::Load(path.to_owned()), LOAD_TIMEOUT, cancelled)? {
            Reply::Loaded => Ok(helper),
            _ => Err(Failure::Stopped),
        }
    }

    /// Returns what the model answers to `messages`, all of it or an error.
    pub fn generate(
        &mut self,
        messages: Vec<Message>,
        max_tokens: u32,
        timeout: Duration,
        cancelled: impl Fn() -> bool,
    ) -> Result<String, Failure> {
        let request = Request::Generate {
            messages,
            max_tokens,
        };
        match self.ask(&request, timeout, cancelled)? {
            Reply::Text(text) => Ok(text),
            _ => Err(self.stop()),
        }
    }

    pub fn if_running(mut self) -> Option<Self> {
        matches!(self.process.try_wait(), Ok(None)).then_some(self)
    }

    fn ask(
        &mut self,
        request: &Request,
        timeout: Duration,
        cancelled: impl Fn() -> bool,
    ) -> Result<Reply, Failure> {
        self.send(request)?;
        let deadline = Instant::now() + timeout;
        let reason = loop {
            match self.replies.recv_timeout(CHECK) {
                Ok(Reply::Problem(problem)) => return Err(Failure::Problem(problem)),
                Ok(reply) => return Ok(reply),
                Err(RecvTimeoutError::Disconnected) => return Err(self.stop()),
                Err(RecvTimeoutError::Timeout) if cancelled() => {
                    break Failure::Problem(Problem::Cancelled);
                }
                Err(RecvTimeoutError::Timeout) if Instant::now() > deadline => {
                    break Failure::TimedOut;
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        // Its one reply must arrive, or it would look like the reply to the next request. Loading
        // cannot be interrupted.
        let loading = matches!(request, Request::Load(_));
        if loading
            || self.send(&Request::Cancel).is_err()
            || self.replies.recv_timeout(PATIENCE).is_err()
        {
            self.stop();
        }
        Err(reason)
    }

    fn send(&mut self, request: &Request) -> Result<(), Failure> {
        let mut line = serde_json::to_vec(request).expect("a request is always valid JSON");
        line.push(b'\n');
        self.input.write_all(&line).map_err(|_| self.stop())
    }

    fn stop(&mut self) -> Failure {
        let _ = self.process.kill();
        let _ = self.process.wait();
        Failure::Stopped
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.stop();
    }
}
