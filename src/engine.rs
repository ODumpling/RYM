//! Dictation from input to delivery, shared by every host.
//!
//! A control thread owns the session, the open recording and the hotkey. A worker thread owns the
//! transcriber and formats and delivers one take at a time, so a new take can record while earlier
//! ones finish, and the texts arrive in the order they were spoken.

use std::any::Any;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, Error, Result, anyhow};

use crate::audio::{Clip, Level, Recording, Sound, Source};
use crate::context::{self, Access, Outcome, Place, Reading, Sources, Summary};
use crate::format::{Answer, Formatter, Provider, Running, quietly};
use crate::hotkey;
use crate::mode::{CustomMode, Mode, PickMode};
use crate::paste::{Delivery, Skipped};
use crate::session::{Action, Input, Session};
use crate::shortcut::{Key, KeyEvent, Shortcuts, Taps};

/// Identifies one recording. A later take has a greater ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TakeId(pub u64);

/// Every take ends with exactly one of `Cancelled`, `NoSpeech`, `Delivered` or `Failed`.
#[derive(Debug)]
pub enum Event {
    /// The input is open.
    Recording {
        take: TakeId,
        mode: Mode,
        /// Time from the request to the open input.
        opened_in: Duration,
        level: Level,
        /// For text while the take records. The clip that is transcribed has all of it anyway.
        sound: Sound,
    },
    /// How it went to read a source that the mode of this take may use. It comes during the recording,
    /// or not at all.
    Context {
        take: TakeId,
        source: context::Source,
        outcome: Outcome,
    },
    /// The recording is complete and waits for the transcriber.
    Transcribing {
        take: TakeId,
        audio: Duration,
    },
    /// What the user said. Keep it to offer it to the user unless a text of this take is `Confirmed`.
    Transcribed {
        take: TakeId,
        text: String,
        /// The result of the recognition, before `Formatter::correct`.
        heard: String,
        /// The mode that was active when the take started.
        mode: Mode,
        /// Time since the recording stopped.
        latency: Duration,
    },
    /// A provider formats the transcript. This can take many seconds, and `cancel` ends it.
    Formatting {
        take: TakeId,
        /// Whether the text leaves this Mac.
        place: Place,
        /// What the provider got besides the transcript.
        context: Summary,
    },
    /// What a provider made of the transcript. It is delivered instead.
    Formatted {
        take: TakeId,
        text: String,
        /// Time since the transcript.
        latency: Duration,
    },
    /// Nothing was delivered. After `Formatting`, offer the transcript to the user.
    Cancelled {
        take: TakeId,
    },
    /// There is nothing to deliver. After `Formatting`, because the provider left out all of the
    /// transcript.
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

/// One line for a log. It never contains the text.
impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Recording { opened_in, .. } => {
                write!(f, "recording, open after {} ms", opened_in.as_millis())
            }
            Self::Context { .. } => f.write_str("context read"),
            Self::Transcribing { audio, .. } => write!(f, "{:.1} s clip", audio.as_secs_f32()),
            Self::Transcribed { latency, .. } => {
                write!(f, "release->transcript {} ms", latency.as_millis())
            }
            Self::Formatting { .. } => f.write_str("formatting"),
            Self::Formatted { latency, .. } => {
                write!(f, "transcript->formatted {} ms", latency.as_millis())
            }
            Self::Cancelled { .. } => f.write_str("discarded"),
            Self::NoSpeech { .. } => f.write_str("no speech"),
            Self::Delivered {
                delivery: Delivery::Confirmed,
                latency,
                ..
            } => write!(f, "release->pasted {} ms", latency.as_millis()),
            Self::Delivered { delivery, .. } => delivery.fmt(f),
            Self::Failed { error, .. } => write!(f, "error: {error:#}"),
            Self::Paused => f.write_str("paused"),
            Self::Resumed => f.write_str("resumed"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Capture,
    Transcription,
    /// Nothing was delivered. Offer the transcript to the user.
    Formatting,
    Delivery,
}

/// An answer to [`Engine::pick_key`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Key(Key),
    /// A key that cannot be a shortcut, or several keys at once. The pick goes on.
    Unusable,
    /// The user pressed Escape.
    Cancelled,
}

/// How often to check that a push-to-talk key is still down if the system can hide its release.
const HOLD_CHECK: Duration = Duration::from_millis(250);

enum Command {
    Session(Input, Instant),
    Context(TakeId, context::Source, Outcome),
    Key(KeyEvent, Instant),
    WatchHotkey {
        shortcuts: Shortcuts,
        keys: Sender<Command>,
        ready: Sender<Result<()>>,
    },
    /// `None` ends a pick.
    Pick(Option<Sender<Pick>>),
    Shutdown,
}

struct Job<D> {
    take: TakeId,
    mode: Mode,
    context: Option<Reading>,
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
        Self::with_formatter(source, Formatter::default(), transcribe, aim)
    }

    /// Like `new`, with a mode for each take and what applies it.
    pub fn with_formatter<D: FnOnce(&str) -> Result<Delivery> + Send + 'static>(
        source: Box<dyn Source>,
        formatter: Formatter,
        transcribe: impl FnMut(&Clip) -> Result<String> + Send + 'static,
        aim: impl Fn() -> D + Send + Sync + 'static,
    ) -> (Self, Receiver<Event>) {
        let (command_tx, commands) = channel();
        let (event_tx, events) = channel();
        let shortcuts = Shortcuts::default();
        let commands = (command_tx.clone(), commands);
        thread::spawn(move || {
            control(
                shortcuts, source, formatter, transcribe, aim, commands, event_tx,
            )
        });
        (Self(command_tx), events)
    }

    /// Dictates with these shortcuts until the next call or shutdown. Returns once they work.
    ///
    /// A new call discards the current recording, because its key may no longer end it.
    pub fn watch_hotkey(&self, shortcuts: Shortcuts) -> Result<()> {
        let (ready, watching) = channel();
        let _ = self.0.send(Command::WatchHotkey {
            shortcuts,
            keys: self.0.clone(),
            ready,
        });
        watching.recv().context("the engine has shut down")?
    }

    /// Discards the current recording, then reads the next key instead of dictating with it. The
    /// receiver ends after a `Key` or `Cancelled`, or when another call takes over. Needs
    /// `watch_hotkey` first.
    pub fn pick_key(&self) -> Receiver<Pick> {
        let (picks, picked) = channel();
        let _ = self.0.send(Command::Pick(Some(picks)));
        picked
    }

    pub fn cancel_pick(&self) {
        let _ = self.0.send(Command::Pick(None));
    }

    /// Starts a hands-free take. Does nothing during a recording.
    pub fn start(&self) {
        self.session(Input::Start);
    }

    /// Finishes the current recording and delivers its text.
    pub fn stop(&self) {
        self.session(Input::Stop);
    }

    /// Discards the current recording. Without one, ends the formatting of a take, so that nothing of
    /// it is delivered. Other takes that already stopped are still delivered.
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
    mut shortcuts: Shortcuts,
    source: Box<dyn Source>,
    formatter: Formatter,
    transcribe: impl FnMut(&Clip) -> Result<String> + Send + 'static,
    aim: impl Fn() -> D + Send + Sync + 'static,
    (own_commands, commands): (Sender<Command>, Receiver<Command>),
    events: Sender<Event>,
) {
    let stopping = Arc::new(AtomicBool::new(false));
    let formatting = Running::default();
    let (jobs, job_rx) = channel();
    let worker = {
        let (stopping, formatting, events) = (stopping.clone(), formatting.clone(), events.clone());
        let (correct, provider, consent) =
            (formatter.correct, formatter.provider, formatter.consent);
        thread::spawn(move || {
            work(
                transcribe,
                correct,
                provider,
                consent,
                job_rx,
                (&stopping, &formatting),
                &events,
            )
        })
    };
    let mut capture = Capture {
        source,
        modes: formatter.mode,
        read: formatter.context,
        aim: Arc::new(aim),
        formatting: formatting.clone(),
        session: Session::default(),
        current: None,
        last: TakeId(0),
        jobs,
        commands: own_commands,
        events: events.clone(),
    };
    let mut hotkey = None;
    let mut taps = Taps::default();
    let mut picking = None;
    // The last time the push-to-talk key was known to be down.
    let mut seen_down = Instant::now();
    // Whether the last check found it up and no command has come since.
    let mut seen_up = false;
    loop {
        let held = matches!(capture.session, Session::Held { .. });
        let command = if held && hotkey::can_miss(shortcuts.hold()) {
            commands.recv_timeout(HOLD_CHECK)
        } else {
            commands.recv().map_err(RecvTimeoutError::from)
        };
        let was_up = std::mem::take(&mut seen_up);
        match command {
            Ok(Command::Session(input, at)) => capture.on(input, at),
            Ok(Command::Context(take, source, outcome)) => {
                capture.show_context(take, source, outcome)
            }
            Ok(Command::Key(KeyEvent::Missed, at)) => {
                taps = Taps::default();
                if held && !hotkey::is_down(shortcuts.hold()) {
                    capture.on(Input::Release, at);
                }
            }
            Ok(Command::Key(event, at)) => {
                let tapped = taps.on(event);
                if picking.is_some() {
                    picking = picking.take().and_then(|picks| pick(picks, event, tapped));
                } else if let Some(input) = shortcuts.input(event, tapped) {
                    seen_down = at;
                    capture.on(input, at);
                }
            }
            Ok(Command::WatchHotkey {
                shortcuts: new,
                keys,
                ready,
            }) => {
                let watching = match hotkey {
                    Some(_) => Ok(()),
                    None => hotkey::Listener::start(move |event, at| {
                        let _ = keys.send(Command::Key(event, at));
                    })
                    .map(|listener| hotkey = Some(listener)),
                };
                if watching.is_ok() {
                    capture.end_recording();
                    shortcuts = new;
                    picking = None;
                }
                let _ = ready.send(watching);
            }
            Ok(Command::Pick(picks)) => {
                if picks.is_some() {
                    capture.end_recording();
                }
                // A key that is already down belongs to what came before.
                taps = Taps::default();
                picking = picks;
            }
            // A password field may have hidden the release.
            Err(RecvTimeoutError::Timeout) => {
                let now = Instant::now();
                if hotkey::is_down(shortcuts.hold()) {
                    seen_down = now;
                } else if was_up {
                    capture.on(Input::Release, seen_down);
                } else {
                    // The release may be on its way, so give it until the next check.
                    seen_up = true;
                }
            }
            Ok(Command::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    stopping.store(true, Ordering::Relaxed);
    formatting.cancel();
    capture.discard();
    drop((capture, hotkey, commands));
    let _ = worker.join();
    // `events` drops last, so the host's receiver ends only now.
}

/// Returns the sender if the pick goes on.
fn pick(picks: Sender<Pick>, event: KeyEvent, tapped: Option<Key>) -> Option<Sender<Pick>> {
    let pick = match (event, tapped) {
        (_, Some(key)) => Pick::Key(key),
        (KeyEvent::Escape, _) => Pick::Cancelled,
        (KeyEvent::Other | KeyEvent::Down { alone: false, .. }, _) => Pick::Unusable,
        // The first half of a tap, or the end of a key that is not one.
        (KeyEvent::Down { .. } | KeyEvent::Up { .. } | KeyEvent::Missed, _) => return Some(picks),
    };
    let _ = picks.send(pick);
    (pick == Pick::Unusable).then_some(picks)
}

/// The take that records now.
struct Take<D> {
    id: TakeId,
    mode: Mode,
    context: Option<Reading>,
    recording: Box<dyn Recording>,
    aiming: JoinHandle<D>,
}

struct Capture<A, D> {
    source: Box<dyn Source>,
    modes: Box<dyn PickMode>,
    read: Arc<context::Read>,
    aim: Arc<A>,
    formatting: Running,
    session: Session,
    current: Option<Take<D>>,
    last: TakeId,
    jobs: Sender<Job<D>>,
    commands: Sender<Command>,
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
            None if input == Input::Cancel => self.formatting.cancel(),
            None => {}
        }
    }

    /// Unlike a cancel, this does not touch a take that already stopped.
    fn end_recording(&mut self) {
        if self.current.is_some() {
            self.on(Input::Cancel, Instant::now());
        }
    }

    fn start(&mut self, at: Instant) {
        self.discard();
        self.last.0 += 1;
        let take = self.last;
        // Aim before the open, which can take long enough for the user to switch apps.
        let aim = self.aim.clone();
        let aiming = thread::spawn(move || aim());
        // At the same time, so that an app that is slow to say which one it is delays no sound.
        let (modes, read, commands) = (&*self.modes, &self.read, &self.commands);
        let (opened, opened_in, (mode, context)) = thread::scope(|scope| {
            let picked = scope.spawn(|| {
                let mode = modes.pick();
                let Mode::Custom(custom) = &mode else {
                    return (mode, None);
                };
                let commands = commands.clone();
                let show = move |source, outcome| {
                    let _ = commands.send(Command::Context(take, source, outcome));
                };
                let context = Reading::start(custom.context, read, show);
                (mode, Some(context))
            });
            let opened = caught(|| self.source.open());
            let opened_in = at.elapsed();
            let picked = picked.join().unwrap_or_else(|panic| resume_unwind(panic));
            (opened, opened_in, picked)
        });
        match opened {
            Ok(recording) => {
                let (level, sound) = (recording.level(), recording.sound());
                self.current = Some(Take {
                    id: take,
                    mode: mode.clone(),
                    context,
                    recording,
                    aiming,
                });
                self.emit(Event::Recording {
                    take,
                    mode,
                    opened_in,
                    level,
                    sound,
                });
            }
            Err(error) => {
                self.session.on(Input::Cancel, at);
                self.fail(take, error);
            }
        }
    }

    fn finish(&mut self, stopped: Instant) {
        let Some(Take {
            id: take,
            mode,
            context,
            recording,
            aiming,
        }) = self.current.take()
        else {
            return;
        };
        match caught(|| recording.finish()) {
            Ok(clip) => {
                self.modes.recorded();
                let audio = Duration::from_secs_f32(clip.seconds());
                self.emit(Event::Transcribing { take, audio });
                let _ = self.jobs.send(Job {
                    take,
                    mode,
                    context,
                    clip,
                    aiming,
                    stopped,
                });
            }
            Err(error) => self.fail(take, error),
        }
    }

    fn discard(&mut self) {
        if let Some(take) = self.current.take() {
            drop(take.recording);
            self.emit(Event::Cancelled { take: take.id });
        }
    }

    /// The event of a take that has stopped comes with its formatting.
    fn show_context(&self, take: TakeId, source: context::Source, outcome: Outcome) {
        if self.current.as_ref().is_some_and(|now| now.id == take) {
            self.emit(Event::Context {
                take,
                source,
                outcome,
            });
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
    correct: impl Fn(&str) -> String,
    provider: impl Fn(&Mode) -> Option<Provider>,
    consent: impl Fn(&CustomMode) -> Sources<Access>,
    jobs: Receiver<Job<D>>,
    (stopping, formatting): (&AtomicBool, &Running),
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
        let heard = match text {
            Ok(text) if text.is_empty() => return Event::NoSpeech { take },
            Ok(text) => text,
            Err(error) => return failed(Stage::Transcription, error),
        };
        let mut text = quietly(|| correct(&heard)).unwrap_or_else(|_| heard.clone());
        let _ = events.send(Event::Transcribed {
            take,
            text: text.clone(),
            heard,
            mode: job.mode.clone(),
            latency: job.stopped.elapsed(),
        });
        let provider = match &job.mode {
            Mode::Plain => Ok(None),
            mode => quietly(|| provider(mode)),
        };
        match provider {
            Ok(None) => {}
            Ok(Some(provider)) => {
                let attempt = formatting.begin();
                // Only now, so that a shutdown is either seen here or ends the attempt.
                if stopping() {
                    return Event::Cancelled { take };
                }
                let context = match (&job.mode, job.context) {
                    (Mode::Custom(mode), Some(reading)) => {
                        reading.finish(provider.place, || consent(mode))
                    }
                    _ => context::Context::default(),
                };
                let summary = context.summary();
                let _ = events.send(Event::Formatting {
                    take,
                    place: provider.place,
                    context: summary,
                });
                let started = Instant::now();
                match attempt.run(provider, &text, context) {
                    Answer::Text(Ok(formatted)) if formatted.is_empty() => {
                        return Event::NoSpeech { take };
                    }
                    Answer::Text(Ok(formatted)) => text = formatted,
                    Answer::Text(Err(error)) => return failed(Stage::Formatting, error),
                    Answer::Cancelled => return Event::Cancelled { take },
                }
                let _ = events.send(Event::Formatted {
                    take,
                    text: text.clone(),
                    latency: started.elapsed(),
                });
                if summary.selected_text == Some(Outcome::Truncated) {
                    return Event::Delivered {
                        take,
                        delivery: Delivery::Skipped(Skipped::SelectionTruncated),
                        latency: job.stopped.elapsed(),
                    };
                }
            }
            Err(error) => return failed(Stage::Formatting, error),
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// An input that takes this long to open.
    struct Input(Duration);

    impl Source for Input {
        fn open(&mut self) -> Result<Box<dyn Recording>> {
            thread::sleep(self.0);
            Clip::from_interleaved(&[0.0], 1, Clip::RATE)?.open()
        }
    }

    fn engine(hold: &str, opens_in: Duration) -> (Engine, Receiver<Event>) {
        let shortcuts = Shortcuts::new(hold.parse().unwrap(), None).unwrap();
        let (command_tx, commands) = channel();
        let (event_tx, events) = channel();
        let transcribe = |_: &Clip| Ok(String::new());
        let aim = || |_: &str| Ok(Delivery::Confirmed);
        let source = Box::new(Input(opens_in));
        let formatter = Formatter::default();
        let commands = (command_tx.clone(), commands);
        thread::spawn(move || {
            control(
                shortcuts, source, formatter, transcribe, aim, commands, event_tx,
            )
        });
        (Engine(command_tx), events)
    }

    fn next(events: &Receiver<Event>) -> Event {
        events.recv_timeout(Duration::from_secs(5)).unwrap()
    }

    fn press(engine: &Engine, name: &str, at: Instant) {
        let key = name.parse().unwrap();
        let event = KeyEvent::Down {
            key,
            alone: true,
            clicks: 0,
        };
        engine.0.send(Command::Key(event, at)).unwrap();
    }

    fn release(engine: &Engine, name: &str) {
        let key = name.parse().unwrap();
        let event = KeyEvent::Up { key, clicks: 0 };
        engine.0.send(Command::Key(event, Instant::now())).unwrap();
    }

    /// Linux hides no release.
    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_hold_ends_even_if_its_release_is_never_seen() {
        let (engine, events) = engine("F13", Duration::ZERO);
        press(&engine, "F13", Instant::now());
        assert!(matches!(next(&events), Event::Recording { .. }));
        // The key was not seen down for the minimum hold.
        assert!(matches!(next(&events), Event::Cancelled { .. }));
    }

    #[test]
    fn a_short_tap_delivers_nothing() {
        let (engine, events) = engine("Right Shift", Duration::ZERO);
        press(&engine, "Right Shift", Instant::now());
        release(&engine, "Right Shift");
        assert!(matches!(next(&events), Event::Recording { .. }));
        assert!(matches!(next(&events), Event::Cancelled { .. }));
        drop(engine);
        assert_eq!(events.iter().count(), 0);
    }

    #[test]
    fn a_release_that_arrives_after_a_check_still_finishes_the_take() {
        let (engine, events) = engine("F13", Duration::from_millis(300));
        press(&engine, "F13", Instant::now());
        assert!(matches!(next(&events), Event::Recording { .. }));
        // The first check has found the key up. The second has not come yet.
        thread::sleep(HOLD_CHECK * 3 / 2);
        release(&engine, "F13");
        assert!(matches!(next(&events), Event::Transcribing { .. }));
    }

    /// In a test the key always looks up. Windows can hide the release of every key, so there it ends at
    /// once.
    #[cfg(not(windows))]
    #[test]
    fn a_modifier_key_that_looks_up_ends_a_hold_only_after_a_pause_of_the_listener() {
        let (engine, events) = engine("Right Shift", Duration::ZERO);
        press(&engine, "Right Shift", Instant::now());
        assert!(matches!(next(&events), Event::Recording { .. }));
        assert!(events.recv_timeout(HOLD_CHECK * 4).is_err());
        let missed = Command::Key(KeyEvent::Missed, Instant::now());
        engine.0.send(missed).unwrap();
        assert!(matches!(next(&events), Event::Transcribing { .. }));
    }

    #[test]
    fn a_pick_ends_the_take_and_keeps_its_keys_from_dictating() {
        let (engine, events) = engine("Right Shift", Duration::ZERO);
        press(&engine, "Right Shift", Instant::now());
        let picks = engine.pick_key();
        release(&engine, "Right Shift");
        engine
            .0
            .send(Command::Key(KeyEvent::Other, Instant::now()))
            .unwrap();
        press(&engine, "Right Shift", Instant::now());
        release(&engine, "Right Shift");
        let key = "Right Shift".parse().unwrap();
        assert_eq!(
            picks.iter().collect::<Vec<_>>(),
            [Pick::Unusable, Pick::Key(key)]
        );

        let picks = engine.pick_key();
        engine.cancel_pick();
        assert_eq!(picks.iter().count(), 0);
        press(&engine, "Right Shift", Instant::now());
        engine.cancel();
        drop(engine);
        let takes = events.iter().map(|event| match event {
            Event::Recording { take, .. } => (take.0, "recording"),
            Event::Cancelled { take } => (take.0, "cancelled"),
            other => panic!("{other:?}"),
        });
        assert_eq!(
            takes.collect::<Vec<_>>(),
            [
                (1, "recording"),
                (1, "cancelled"),
                (2, "recording"),
                (2, "cancelled")
            ]
        );
    }
}
