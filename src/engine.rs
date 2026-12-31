//! Dictation from input to delivery, shared by every host.
//!
//! A control thread owns the session, the open recording and the hotkey. A worker thread owns the
//! transcriber and delivers one take at a time, so a new take can record while earlier ones finish.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, Error, Result, anyhow};

use crate::audio::{Clip, Recording, Source};
use crate::hotkey;
use crate::paste::Delivery;
use crate::session::{Action, Input, Session};

/// Identifies one recording. A later take has a greater ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TakeId(pub u64);

/// Every take ends with exactly one of `Cancelled`, `NoSpeech`, `Delivered` or `Failed`.
#[derive(Debug)]
pub enum Event {
    /// The input is open.
    Recording {
        take: TakeId,
        /// Time from the request to the open input.
        opened_in: Duration,
    },
    /// The recording is complete and waits for the transcriber.
    Transcribing {
        take: TakeId,
        audio: Duration,
    },
    /// The text, before delivery. Keep it to offer to the user unless its delivery is `Confirmed`.
    Transcribed {
        take: TakeId,
        text: String,
        /// Time since the recording stopped.
        latency: Duration,
    },
    Cancelled {
        take: TakeId,
    },
    NoSpeech {
        take: TakeId,
    },
    Delivered {
        take: TakeId,
        delivery: Delivery,
        /// Time from the stop of the recording to this outcome.
        latency: Duration,
    },
    Failed {
        take: TakeId,
        stage: Stage,
        error: Error,
    },
    /// The input is released and no take starts until `Resumed`.
    Paused,
    Resumed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Capture,
    Transcription,
    Delivery,
}

enum Command {
    Session(Input, Instant),
    WatchHotkey {
        inputs: Sender<Command>,
        ready: Sender<Result<()>>,
    },
    Shutdown,
}

struct Job<D> {
    take: TakeId,
    clip: Clip,
    aiming: JoinHandle<D>,
    stopped: Instant,
}

/// Controls a running engine. No method except `watch_hotkey` waits, so call them from any thread.
/// Dropping it shuts the engine down.
pub struct Engine(Sender<Command>);

impl Engine {
    /// `transcribe` returns an empty string for a clip without speech. `aim` picks the
    /// destination when a take starts. It has its own thread, so it does not delay the input. The
    /// function it returns delivers the text there. `transcribe` and the delivery run on the worker
    /// thread.
    ///
    /// The receiver ends once the engine has released the input, the hotkey and its threads.
    pub fn new<D: FnOnce(&str) -> Result<Delivery> + Send + 'static>(
        source: Box<dyn Source>,
        transcribe: impl FnMut(&Clip) -> Result<String> + Send + 'static,
        aim: impl Fn() -> D + Send + Sync + 'static,
    ) -> (Self, Receiver<Event>) {
        let (command_tx, commands) = channel();
        let (event_tx, events) = channel();
        thread::spawn(move || control(source, transcribe, aim, commands, event_tx));
        (Self(command_tx), events)
    }

    /// Starts and cancels takes with the push-to-talk key until shutdown. Returns once the key is
    /// being watched.
    pub fn watch_hotkey(&self) -> Result<()> {
        let (ready, watching) = channel();
        let inputs = self.0.clone();
        let _ = self.0.send(Command::WatchHotkey { inputs, ready });
        watching.recv().context("the engine has shut down")?
    }

    /// Starts a hands-free take. Does nothing during a recording.
    pub fn start(&self) {
        self.session(Input::Start);
    }

    /// Finishes the current recording and delivers its text.
    pub fn stop(&self) {
        self.session(Input::Stop);
    }

    /// Discards the current recording. Takes that already stopped are still delivered.
    pub fn cancel(&self) {
        self.session(Input::Cancel);
    }

    /// Discards the current recording and ignores the hotkey and `start` until `resume`. Takes that
    /// already stopped are still delivered.
    pub fn pause(&self) {
        self.session(Input::Pause);
    }

    pub fn resume(&self) {
        self.session(Input::Resume);
    }

    /// Cancels the current recording and every take whose delivery has not begun, then releases
    /// everything. Wait for the event receiver to end before you exit, or a delivery in progress
    /// can lose the user's clipboard.
    pub fn shutdown(&self) {
        let _ = self.0.send(Command::Shutdown);
    }

    fn session(&self, input: Input) {
        let _ = self.0.send(Command::Session(input, Instant::now()));
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn control<D: FnOnce(&str) -> Result<Delivery> + Send + 'static>(
    source: Box<dyn Source>,
    transcribe: impl FnMut(&Clip) -> Result<String> + Send + 'static,
    aim: impl Fn() -> D + Send + Sync + 'static,
    commands: Receiver<Command>,
    events: Sender<Event>,
) {
    let stopping = Arc::new(AtomicBool::new(false));
    let (jobs, job_rx) = channel();
    let worker = {
        let (stopping, events) = (stopping.clone(), events.clone());
        thread::spawn(move || work(transcribe, job_rx, &stopping, &events))
    };
    let mut capture = Capture {
        source,
        aim: Arc::new(aim),
        session: Session::default(),
        current: None,
        last: TakeId(0),
        jobs,
        events: events.clone(),
    };
    let mut hotkey = None;
    for command in &commands {
        match command {
            Command::Session(input, at) => capture.on(input, at),
            Command::WatchHotkey { inputs, ready } => {
                let watching = match hotkey {
                    Some(_) => Ok(()),
                    None => hotkey::Listener::start(move |input, at| {
                        let _ = inputs.send(Command::Session(input, at));
                    })
                    .map(|listener| hotkey = Some(listener)),
                };
                let _ = ready.send(watching);
            }
            Command::Shutdown => break,
        }
    }
    stopping.store(true, Ordering::Relaxed);
    capture.discard();
    drop((capture, hotkey, commands));
    let _ = worker.join();
    // `events` drops last, so the host's receiver ends only now.
}

struct Capture<A, D> {
    source: Box<dyn Source>,
    aim: Arc<A>,
    session: Session,
    current: Option<(TakeId, Box<dyn Recording>, JoinHandle<D>)>,
    last: TakeId,
    jobs: Sender<Job<D>>,
    events: Sender<Event>,
}

impl<A: Fn() -> D + Send + Sync + 'static, D: Send + 'static> Capture<A, D> {
    fn on(&mut self, input: Input, at: Instant) {
        match self.session.on(input, at) {
            Some(Action::Start) => self.start(at),
            Some(Action::Finish) => self.finish(at),
            Some(Action::Discard) => self.discard(),
            Some(Action::Pause) => {
                self.discard();
                self.emit(Event::Paused);
            }
            Some(Action::Resume) => self.emit(Event::Resumed),
            None => {}
        }
    }

    fn start(&mut self, at: Instant) {
        self.discard();
        self.last.0 += 1;
        let take = self.last;
        // Aim before the open, which can take long enough for the user to switch apps.
        let aim = self.aim.clone();
        let aiming = thread::spawn(move || aim());
        match caught(|| self.source.open()) {
            Ok(recording) => {
                self.current = Some((take, recording, aiming));
                let opened_in = at.elapsed();
                self.emit(Event::Recording { take, opened_in });
            }
            Err(error) => {
                self.session.on(Input::Cancel, at);
                self.fail(take, error);
            }
        }
    }

    fn finish(&mut self, stopped: Instant) {
        let Some((take, recording, aiming)) = self.current.take() else {
            return;
        };
        match caught(|| recording.finish()) {
            Ok(clip) => {
                let audio = Duration::from_secs_f32(clip.seconds());
                self.emit(Event::Transcribing { take, audio });
                let _ = self.jobs.send(Job {
                    take,
                    clip,
                    aiming,
                    stopped,
                });
            }
            Err(error) => self.fail(take, error),
        }
    }

    fn discard(&mut self) {
        if let Some((take, recording, _)) = self.current.take() {
            drop(recording);
            self.emit(Event::Cancelled { take });
        }
    }

    fn fail(&self, take: TakeId, error: Error) {
        self.emit(Event::Failed {
            take,
            stage: Stage::Capture,
            error,
        });
    }

    fn emit(&self, event: Event) {
        let _ = self.events.send(event);
    }
}

fn work<D: FnOnce(&str) -> Result<Delivery>>(
    mut transcribe: impl FnMut(&Clip) -> Result<String>,
    jobs: Receiver<Job<D>>,
    stopping: &AtomicBool,
    events: &Sender<Event>,
) {
    let stopping = || stopping.load(Ordering::Relaxed);
    let mut process = |job: Job<D>| {
        let take = job.take;
        let failed = |stage, error| Event::Failed { take, stage, error };
        if stopping() {
            return Event::Cancelled { take };
        }
        let text = caught(|| transcribe(&job.clip));
        if stopping() {
            return Event::Cancelled { take };
        }
        let text = match text {
            Ok(text) if text.is_empty() => return Event::NoSpeech { take },
            Ok(text) => text,
            Err(error) => return failed(Stage::Transcription, error),
        };
        let _ = events.send(Event::Transcribed {
            take,
            text: text.clone(),
            latency: job.stopped.elapsed(),
        });
        let deliver = job.aiming.join();
        if stopping() {
            return Event::Cancelled { take };
        }
        match caught(|| deliver.unwrap_or_else(|panic| resume_unwind(panic))(&text)) {
            Ok(delivery) => Event::Delivered {
                take,
                delivery,
                latency: job.stopped.elapsed(),
            },
            Err(error) => failed(Stage::Delivery, error),
        }
    };
    for job in jobs {
        let _ = events.send(process(job));
    }
}

/// Turns a panic into an error, so that one bad take does not end dictation.
pub(crate) fn caught<T>(run: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|panic| Err(panic_error(&*panic)))
}

fn panic_error(panic: &(dyn Any + Send)) -> Error {
    let message = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or("unknown cause");
    anyhow!("panicked: {message}")
}
