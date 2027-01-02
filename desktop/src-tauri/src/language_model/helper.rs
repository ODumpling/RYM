//! Runs the helper process that holds a language model.

use std::path::Path;
use std::time::Duration;

use super::protocol::{Message, Problem, Reply, Request, Role};
use crate::process::{Interrupted, Process};

const LOAD_TIMEOUT: Duration = Duration::from_secs(120);
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);

/// A process with one loaded model. Dropping it ends the process, which frees the memory.
pub struct Helper(Process<Reply>);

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

impl From<Interrupted> for Failure {
    fn from(interrupted: Interrupted) -> Self {
        match interrupted {
            Interrupted::Cancelled => Self::Problem(Problem::Cancelled),
            Interrupted::TimedOut => Self::TimedOut,
            Interrupted::Stopped => Self::Stopped,
        }
    }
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
        let mut helper = Self(Process::start(program)?);
        match helper.ask(&Request::Load(path.to_owned()), LOAD_TIMEOUT, cancelled)? {
            Reply::Loaded => Ok(helper),
            _ => Err(Failure::Stopped),
        }
    }

    /// Has `program` find out whether the file at `path` can be loaded, without its weights.
    pub fn check(program: &Path, path: &Path) -> Result<(), Failure> {
        let request = Request::Check(path.to_owned());
        let mut helper = Self(Process::start(program)?);
        match helper.ask(&request, CHECK_TIMEOUT, || false)? {
            Reply::Checked => Ok(()),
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
            _ => Err(self.0.stop().into()),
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
            _ => Err(self.0.stop().into()),
        }
    }

    pub fn if_running(mut self) -> Option<Self> {
        self.0.is_running().then_some(self)
    }

    fn ask(
        &mut self,
        request: &Request,
        timeout: Duration,
        cancelled: impl Fn() -> bool,
    ) -> Result<Reply, Failure> {
        // Loading cannot be interrupted.
        let cancel = (!matches!(request, Request::Load(_))).then_some(&Request::Cancel);
        match self.0.ask(request, &[], cancel, timeout, cancelled)? {
            Reply::Problem(problem) => Err(Failure::Problem(problem)),
            reply => Ok(reply),
        }
    }
}
