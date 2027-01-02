//! Runs the helper process that holds a language model.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use super::protocol::{Message, Problem, Reply, Request, Role};

const LOAD_TIMEOUT: Duration = Duration::from_secs(120);
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);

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
    /// The file is for another slot, so RYM did not start the helper.
    #[allow(dead_code)] // The tests compile this file too, and have no slots.
    Misfit,
    /// The process ended or did not answer. It is of no further use.
    Stopped,
}

/// The most tokens for an edit of this many bytes. A token has at least one, and most have about four,
/// but not in a list of numbers. Only for a model that repeats itself and never stops.
pub fn budget(bytes: usize) -> u32 {
    256 + bytes as u32
}

/// One conversation: the system prompt, earlier turns of the user with their answers, and the last turn.
pub fn messages(task: &str, examples: Vec<(String, String)>, request: String) -> Vec<Message> {
    let message = |role, content| Message { role, content };
    let mut messages = vec![message(Role::System, task.into())];
    for (user, answer) in examples {
        messages.push(message(Role::User, user));
        messages.push(message(Role::Assistant, answer));
    }
    messages.push(message(Role::User, request));
    messages
}

impl Helper {
    /// Starts `program` and waits until it has loaded the model at `path`.
    pub fn load(
        program: &Path,
        path: &Path,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self, Failure> {
        let mut helper = Self::start(program)?;
        match helper.ask(&Request::Load(path.to_owned()), LOAD_TIMEOUT, cancelled)? {
            Reply::Loaded => Ok(helper),
            _ => Err(Failure::Stopped),
        }
    }

    /// Has `program` find out whether the file at `path` can be loaded, without its weights.
    pub fn check(program: &Path, path: &Path) -> Result<(), Failure> {
        let request = Request::Check(path.to_owned());
        match Self::start(program)?.ask(&request, CHECK_TIMEOUT, || false)? {
            Reply::Checked => Ok(()),
            _ => Err(Failure::Stopped),
        }
    }

    fn start(program: &Path) -> Result<Self, Failure> {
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
        Ok(Self {
            process,
            input,
            replies,
        })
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

    /// The most tokens that an answer to `messages` can have, 0 if they do not fit.
    pub fn room(
        &mut self,
        messages: Vec<Message>,
        timeout: Duration,
        cancelled: impl Fn() -> bool,
    ) -> Result<u32, Failure> {
        match self.ask(&Request::Measure(messages), timeout, cancelled)? {
            Reply::Room(tokens) => Ok(tokens),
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
