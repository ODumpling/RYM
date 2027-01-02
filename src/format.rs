//! The optional step between a transcript and its delivery, which writes it in the style of a mode.

use std::cell::Cell;
use std::io::{self, Write};
use std::panic::{AssertUnwindSafe, catch_unwind, set_hook, take_hook};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, Once};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, ensure};

use crate::context::{self, Access, Context, Place, Sources};
use crate::mode::{CustomMode, Mode, PickMode};

/// Enough for a cold local model and some hundred words. The user can cancel earlier.
pub const TIMEOUT: Duration = Duration::from_secs(30);

/// How an engine formats its takes.
pub struct Formatter {
    pub mode: Box<dyn PickMode>,
    /// Corrects each transcript, in every mode and before a provider gets it. The event `Transcribed`
    /// keeps what was heard.
    pub correct: Box<dyn Fn(&str) -> String + Send>,
    /// Asked for each finished transcript, unless the mode is plain.
    pub provider: Box<ChooseProvider>,
    /// Asked when a take starts, for each source that its mode may use and for no other.
    pub context: Arc<context::Read>,
    /// What the mode may do with each source at this moment. Asked just before a remote provider runs,
    /// so that taking back the consent also counts for a take that already started.
    pub consent: Box<Consent>,
}

pub type Consent = dyn Fn(&CustomMode) -> Sources<Access> + Send;

/// What applies the mode. With `None`, the transcript is delivered as it is.
pub type ChooseProvider = dyn Fn(&Mode) -> Option<Provider> + Send;

/// Every take is plain.
impl Default for Formatter {
    fn default() -> Self {
        Self {
            mode: Box::new(|| Mode::Plain),
            correct: Box::new(str::to_owned),
            provider: Box::new(|_| None),
            context: Arc::new(context::read),
            consent: Box::new(|_| Sources::default()),
        }
    }
}

/// A local or remote language model.
pub struct Provider {
    /// Decides which context it gets. Everything that sends text to a server is `Remote`.
    pub place: Place,
    /// Counts from the finished transcript. Then the engine gives up, even if `format` goes on.
    pub timeout: Duration,
    /// Whether no text can be right, as for a transcript of only filler words. Then the take ends
    /// without a delivery. Otherwise it is a failure.
    pub may_be_empty: bool,
    /// Returns the whole text. It has its own thread, so it may wait. Its error is shown to the user
    /// and logged, so it must be a sentence without any of the text, the prompt or a key. Only the
    /// outermost message counts, because a cause can quote them.
    pub format: Box<Format>,
}

pub type Format = dyn FnOnce(&Request) -> Result<String> + Send;

impl Provider {
    pub fn new(
        place: Place,
        format: impl FnOnce(&Request) -> Result<String> + Send + 'static,
    ) -> Self {
        Self {
            place,
            timeout: TIMEOUT,
            may_be_empty: false,
            format: Box::new(format),
        }
    }
}

/// One transcript to format.
pub struct Request {
    pub transcript: String,
    /// Only what the user lets this provider have. [`Context::quoted`] puts it into a prompt.
    pub context: Context,
    deadline: Instant,
    given_up: Arc<AtomicBool>,
}

impl Request {
    pub fn time_left(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    /// Whether nobody waits for the text any more. Ask often, and stop working if so.
    pub fn is_cancelled(&self) -> bool {
        self.given_up.load(Ordering::Relaxed)
    }
}

pub(crate) enum Answer {
    Text(Result<String>),
    Cancelled,
}

/// The attempt that runs now, if any, for whoever may cancel it.
#[derive(Clone, Default)]
pub(crate) struct Running(Arc<Mutex<Option<Sender<Answer>>>>);

/// The first answer counts. A later one has nobody left to receive it.
pub(crate) struct Attempt {
    running: Running,
    sender: Sender<Answer>,
    answers: Receiver<Answer>,
}

impl Running {
    /// From now on, `cancel` ends this attempt.
    pub fn begin(&self) -> Attempt {
        let (sender, answers) = channel();
        *self.0.lock().unwrap() = Some(sender.clone());
        Attempt {
            running: self.clone(),
            sender,
            answers,
        }
    }

    pub fn cancel(&self) {
        if let Some(attempt) = &*self.0.lock().unwrap() {
            let _ = attempt.send(Answer::Cancelled);
        }
    }
}

impl Attempt {
    /// Waits for the text, a cancel or the timeout, but never for a provider that hangs.
    pub fn run(&self, provider: Provider, transcript: &str, context: Context) -> Answer {
        // The user can cancel while the context is still read. Then the provider gets nothing.
        if let Ok(answer) = self.answers.try_recv() {
            return answer;
        }
        let given_up = Arc::new(AtomicBool::new(false));
        let deadline = Instant::now() + provider.timeout;
        let request = Request {
            transcript: transcript.into(),
            context,
            deadline,
            given_up: given_up.clone(),
        };
        let sender = self.sender.clone();
        thread::spawn(move || {
            let text = quietly(|| (provider.format)(&request))
                .and_then(|text| text.map_err(|error| anyhow!("{error}")));
            let _ = sender.send(Answer::Text(text.and_then(|text| {
                // Also because a line break at the end can run a command in a terminal.
                let text = text.trim();
                ensure!(
                    provider.may_be_empty || !text.is_empty(),
                    "The language model returned no text."
                );
                Ok(text.into())
            })));
        });
        let time_left = deadline.saturating_duration_since(Instant::now());
        let answer = self.answers.recv_timeout(time_left);
        given_up.store(true, Ordering::Relaxed);
        match answer {
            Ok(Answer::Cancelled) => Answer::Cancelled,
            Ok(answer) if Instant::now() < deadline => answer,
            _ => Answer::Text(Err(anyhow!("The language model took too long."))),
        }
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        *self.running.0.lock().unwrap() = None;
    }
}

thread_local!(static QUIET: Cell<bool> = const { Cell::new(false) });

/// Turns a panic into an error. Neither the error nor the log gets its message, which can quote the
/// text.
pub(crate) fn quietly<T>(run: impl FnOnce() -> T) -> Result<T> {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let usual = take_hook();
        set_hook(Box::new(move |panic| match panic.location() {
            Some(place) if QUIET.get() => {
                // Not `eprintln`, whose own panic without a terminal would end RYM.
                let _ = writeln!(io::stderr(), "formatting panicked at {place}");
            }
            _ if QUIET.get() => {}
            _ => usual(panic),
        }));
    });
    QUIET.set(true);
    let result = catch_unwind(AssertUnwindSafe(run));
    QUIET.set(false);
    result.map_err(|_| anyhow!("The language model failed."))
}
