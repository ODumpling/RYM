//! Records a meeting: the microphone and the sound of this Mac, apart, on one clock.
//!
//! A control thread owns the inputs and turns their sound into [`Event`]s. It opens an input only
//! while that track records, so macOS shows its indicator for exactly that time.

mod queue;
mod stuck;
mod timeline;

use std::collections::VecDeque;
use std::ops::{Add, Range, Sub};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;

pub use self::queue::Events;
use self::queue::Queue;
use self::stuck::{Verdict, Watch};
use self::timeline::{Piece, Timeline};
use crate::audio::Clip;
use crate::engine::caught;
#[cfg(target_os = "macos")]
pub use crate::platform::devices::ask_for_system_audio;
pub use crate::platform::devices::{Devices, audio_users};

/// An app that uses sound now, or a part of one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioUser {
    /// Its bundle identifier on a Mac, where a helper of an app has its own. Elsewhere the name of the
    /// program.
    pub app: String,
    pub input: bool,
    pub output: bool,
}

/// Nanoseconds on the clock that the system stamps the sound of every device with. It starts with the
/// computer, and stands still while that sleeps. On a Mac, it is `mach_absolute_time`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HostTime(pub u64);

impl HostTime {
    pub fn now() -> Self {
        HostTime(crate::platform::nanos())
    }
}

impl Add<Duration> for HostTime {
    type Output = Self;

    fn add(self, time: Duration) -> Self {
        Self(self.0 + time.as_nanos() as u64)
    }
}

/// Zero if the other is later.
impl Sub for HostTime {
    type Output = Duration;

    fn sub(self, other: Self) -> Duration {
        Duration::from_nanos(self.0.saturating_sub(other.0))
    }
}

/// The tracks are never mixed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Track {
    /// The chosen input, or else the default one.
    Microphone,
    /// What all apps play, before the volume of the Mac.
    System,
}

/// Sound of one track, about 100 ms.
#[derive(Clone, Debug, PartialEq)]
pub struct Buffer {
    pub track: Track,
    /// When the first sample was heard.
    pub at: HostTime,
    /// Mono at [`Clip::RATE`].
    pub samples: Vec<f32>,
}

impl Buffer {
    pub fn end(&self) -> HostTime {
        self.at + length(self.samples.len())
    }

    /// The loudest sample, where 1.0 is full scale.
    pub fn peak(&self) -> f32 {
        self.samples.iter().fold(0.0, |peak, s| peak.max(s.abs()))
    }
}

fn length(samples: usize) -> Duration {
    Duration::from_nanos(samples as u64 * 1_000_000_000 / u64::from(Clip::RATE))
}

/// What happens on the tracks. The events of one track come in the order of their times.
///
/// From its `On` to its `Off`, all time of a track is in an `Audio` or a `Dropped`, to within
/// [`JITTER`]. `at` is measured for each buffer, so place it by that and do not count samples: the
/// clocks of two devices drift apart.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The track records from `at` on.
    On {
        track: Track,
        at: HostTime,
        /// The name of the input, for the user.
        input: String,
    },
    Audio(Buffer),
    /// This part is missing, because this Mac or the reader of the events was too slow, or macOS
    /// lost the sound of an app.
    Dropped {
        track: Track,
        from: HostTime,
        to: HostTime,
    },
    /// The track still records, but nothing was to hear since then. A muted or wrong input looks
    /// like this too.
    Silent {
        track: Track,
        since: HostTime,
    },
    /// The end of a `Silent`.
    Heard {
        track: Track,
        at: HostTime,
    },
    /// The track has no sound from `at` on, and its input is released. It comes again if the reason
    /// changes.
    Off {
        track: Track,
        at: HostTime,
        why: Why,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    Paused,
    /// Only the microphone can be muted.
    Muted,
    /// The user chose another input, which comes next.
    InputChanged,
    /// The input failed or is gone. RYM keeps trying to open it, or what replaces it.
    Lost(String),
    /// The meeting is over.
    Stopped,
}

/// The clocks of devices and of the Mac may disagree by this much without a `Dropped`.
pub const JITTER: Duration = Duration::from_millis(5);

/// Opens what the tracks record from.
pub trait Inputs: Send {
    /// What `open` would open now, or `None` if there is nothing. If it changes, the track moves
    /// over.
    fn current(&mut self, track: Track) -> Option<u64>;

    /// Starts an input. Dropping it stops the sound and releases everything.
    fn open(&mut self, track: Track, sink: Sink) -> Result<Opened>;

    /// Whether any app plays, so that the system audio should have sound.
    fn is_playing(&mut self) -> bool;
}

pub struct Opened {
    pub name: String,
    pub rate: u32,
    /// Holds the input open.
    pub guard: Box<dyn Send>,
}

/// Where an input leaves its sound. It never waits, because Core Audio does not either.
pub struct Sink {
    input: u64,
    waiting: Arc<AtomicUsize>,
    messages: Sender<Message>,
}

impl Sink {
    /// The buffers that may wait for the control thread, some seconds. The timeline shows the loss
    /// of any more.
    const LIMIT: usize = 1024;

    /// `samples` are mono at the rate of the input. `at` is when the first one was heard.
    pub fn hear(&self, at: HostTime, samples: Vec<f32>) {
        if self.waiting.fetch_add(1, Ordering::Relaxed) < Self::LIMIT {
            let _ = self.messages.send(Message::Sound {
                input: self.input,
                at,
                samples,
            });
        } else {
            self.waiting.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

enum Message {
    Sound {
        input: u64,
        at: HostTime,
        samples: Vec<f32>,
    },
    User(Command, HostTime),
}

#[derive(Clone, Copy)]
enum Command {
    Pause(bool),
    Mute(bool),
    Stop,
}

impl Command {
    fn ends(self, track: Track) -> bool {
        match self {
            Self::Pause(paused) => paused,
            Self::Mute(muted) => muted && track == Track::Microphone,
            Self::Stop => true,
        }
    }
}

/// A meeting that records. No method waits. Dropping it stops the meeting.
pub struct Meeting(Sender<Message>);

impl Meeting {
    /// Records these tracks until `stop`. The events end once every input is released.
    pub fn start(inputs: Box<dyn Inputs>, tracks: &[Track]) -> (Self, Events) {
        let (messages, received) = channel();
        let (queue, events) = queue::new();
        let tracks = tracks.iter().map(|track| Channel {
            track: *track,
            input: None,
            next: None,
            watch: Watch::new(),
            off: None,
            tried: None,
        });
        let recorder = Recorder {
            inputs,
            tracks: tracks.collect(),
            paused: false,
            muted: false,
            last_input: 0,
            waiting: Arc::default(),
            messages: messages.clone(),
            mail: Mail {
                received,
                later: VecDeque::new(),
            },
            queue,
        };
        thread::spawn(move || recorder.run());
        (Self(messages), events)
    }

    /// Releases every input until `resume`.
    pub fn pause(&self) {
        self.tell(Command::Pause(true));
    }

    pub fn resume(&self) {
        self.tell(Command::Pause(false));
    }

    /// Releases the microphone until `unmute`.
    pub fn mute(&self) {
        self.tell(Command::Mute(true));
    }

    pub fn unmute(&self) {
        self.tell(Command::Mute(false));
    }

    pub fn stop(&self) {
        self.tell(Command::Stop);
    }

    fn tell(&self, command: Command) {
        let _ = self.0.send(Message::User(command, HostTime::now()));
    }
}

impl Drop for Meeting {
    fn drop(&mut self) {
        self.stop();
    }
}

/// How often to look for a lost or another input.
const CHECK: Duration = Duration::from_millis(250);
/// Between attempts to open a lost input.
const RETRY: Duration = Duration::from_secs(1);
/// Buffers come every 11 ms or so, also in silence. After this long without one, the input is lost.
const STALLED: Duration = Duration::from_secs(1);
/// The same for the first one. A Bluetooth headset takes its time.
const SLOW_START: Duration = Duration::from_secs(4);
/// After this long without a sample above `QUIET`, a track is silent.
const SILENCE: Duration = Duration::from_secs(10);
const QUIET: f32 = 0.001;

struct Recorder {
    inputs: Box<dyn Inputs>,
    tracks: Vec<Channel>,
    paused: bool,
    muted: bool,
    last_input: u64,
    waiting: Arc<AtomicUsize>,
    messages: Sender<Message>,
    mail: Mail,
    queue: Queue,
}

struct Channel {
    track: Track,
    input: Option<Input>,
    /// Takes over once it has sound, so that nothing is missing between the two.
    next: Option<Input>,
    /// Of the system audio only.
    watch: Watch,
    /// Why there is no sound, as the last event said.
    off: Option<Why>,
    tried: Option<Instant>,
}

struct Input {
    id: u64,
    /// What `Inputs::current` said about it.
    device: Option<u64>,
    name: String,
    timeline: Timeline,
    is_on: bool,
    opened: HostTime,
    quiet_since: Option<HostTime>,
    silent: bool,
    guard: Box<dyn Send>,
}

struct Mail {
    received: Receiver<Message>,
    /// What came while an input closed, for the other input or from the user.
    later: VecDeque<Message>,
}

impl Recorder {
    fn run(mut self) {
        self.follow(HostTime::now(), true);
        let mut checked = Instant::now();
        loop {
            match self.mail.next(CHECK.saturating_sub(checked.elapsed())) {
                Some(Message::Sound { input, at, samples }) => {
                    if !self.hear(input, at, &samples) {
                        self.follow(at, false);
                    }
                }
                Some(Message::User(Command::Stop, at)) => {
                    for index in 0..self.tracks.len() {
                        self.turn_off(index, at, Why::Stopped);
                    }
                    return;
                }
                Some(Message::User(Command::Pause(paused), at)) => {
                    self.paused = paused;
                    self.follow(at, true);
                }
                Some(Message::User(Command::Mute(muted), at)) => {
                    self.muted = muted;
                    self.follow(at, true);
                }
                // All sound that has arrived is on its track, so what is missing now is late.
                None => {
                    self.follow(HostTime::now(), false);
                    checked = Instant::now();
                }
            }
        }
    }

    /// Opens and closes inputs until they match what the user wants and what is connected. All that
    /// arrived until `at` is on its track. While one input closes, sound of the other one waits.
    fn follow(&mut self, at: HostTime, at_once: bool) {
        for index in 0..self.tracks.len() {
            let track = self.tracks[index].track;
            let unwanted = if self.paused {
                Some(Why::Paused)
            } else if self.muted && track == Track::Microphone {
                Some(Why::Muted)
            } else {
                None
            };
            if let Some(why) = unwanted {
                self.turn_off(index, at, why);
                continue;
            }
            let device = self.inputs.current(track);
            if let Some(input) = &self.tracks[index].input {
                let end = self.tracks[index].watch.end().max(input.timeline.end());
                let Some(why) = input.fault(device, end, at) else {
                    self.renew_if_stuck(index, device);
                    continue;
                };
                self.turn_off(index, HostTime::now(), why);
            } else if !at_once
                && let Some(tried) = self.tracks[index].tried
                && tried.elapsed() < RETRY
            {
                continue;
            }
            self.turn_on(index, device);
        }
    }

    fn turn_on(&mut self, index: usize, device: Option<u64>) {
        let opened = self.open(index, device);
        self.tracks[index].tried = Some(Instant::now());
        match opened {
            Ok(input) => {
                self.tracks[index].input = Some(input);
                self.tracks[index].watch = Watch::new();
            }
            Err(error) => self.show_off(index, HostTime::now(), Why::Lost(format!("{error:#}"))),
        }
    }

    /// Opens the system audio again beside the open one, which may have lost the sound of an app. If
    /// that fails, the open one goes on until the next time.
    fn renew_if_stuck(&mut self, index: usize, device: Option<u64>) {
        let Channel {
            track, watch, next, ..
        } = &mut self.tracks[index];
        if next
            .as_ref()
            .is_some_and(|next| HostTime::now() - next.opened > SLOW_START)
        {
            *next = None;
        }
        let is_due = *track == Track::System && next.is_none() && watch.suspects();
        if is_due && self.inputs.is_playing() {
            let opened = self.open(index, device);
            let Channel { next, watch, .. } = &mut self.tracks[index];
            match opened {
                Ok(input) => {
                    *next = Some(input);
                    watch.renew();
                }
                Err(_) => watch.retry(),
            }
        }
    }

    /// The new input has sound from `at` on, so the old one can go.
    fn take_over(&mut self, index: usize, at: HostTime) {
        let Some(old) = &mut self.tracks[index].input else {
            return;
        };
        let id = old.id;
        old.guard = Box::new(());
        old.timeline.end_at(at);
        for (at, samples) in self.mail.sound_of(id) {
            self.hear(id, at, &samples);
        }
        self.tracks[index].watch.take_over(at);
        let Channel { input, next, .. } = &mut self.tracks[index];
        let (Some(old), Some(mut new)) = (input, next.take()) else {
            return;
        };
        let rest = old.timeline.finish();
        if let Some(end) = old.timeline.end() {
            new.timeline.go_on_from(end);
        }
        self.give(index, rest);
        self.tracks[index].input = self.tracks[index].input.take().map(|old| Input {
            is_on: old.is_on,
            quiet_since: old.quiet_since,
            silent: old.silent,
            ..new
        });
    }

    fn open(&mut self, index: usize, device: Option<u64>) -> Result<Input> {
        let track = self.tracks[index].track;
        self.last_input += 1;
        let sink = Sink {
            input: self.last_input,
            waiting: self.waiting.clone(),
            messages: self.messages.clone(),
        };
        let from = HostTime::now();
        let opened = caught(|| self.inputs.open(track, sink))?;
        Ok(Input {
            id: self.last_input,
            device,
            name: opened.name,
            timeline: Timeline::new(opened.rate, from)?,
            is_on: false,
            opened: HostTime::now(),
            quiet_since: None,
            silent: false,
            guard: opened.guard,
        })
    }

    /// Releases the input, then gives out what it heard until `at`.
    fn turn_off(&mut self, index: usize, at: HostTime, why: Why) {
        let mut end = at;
        let track = self.tracks[index].track;
        self.tracks[index].next = None;
        if let Some(input) = &mut self.tracks[index].input {
            let id = input.id;
            // No more sound arrives once this is gone.
            input.guard = Box::new(());
            let sound = self.mail.sound_of(id);
            // The user can have paused or stopped since. Nothing after that may get in.
            let next = self.mail.next_end(track);
            end = next.map_or(at, |next| next.min(at));
            input.timeline.end_at(end);
            for (at, samples) in sound {
                self.hear(id, at, &samples);
            }
            let silence = self.tracks[index].watch.release();
            self.keep_silence(index, silence);
        }
        if let Some(input) = &mut self.tracks[index].input {
            let rest = input.timeline.finish();
            end = input.timeline.end().unwrap_or(end);
            self.give(index, rest);
            self.tracks[index].input = None;
        }
        self.show_off(index, end, why);
    }

    /// Says so once, however often the input fails again.
    fn show_off(&mut self, index: usize, at: HostTime, why: Why) {
        let Channel { track, off, .. } = &mut self.tracks[index];
        let same = match (&*off, &why) {
            (Some(Why::Lost(_)), Why::Lost(_)) => true,
            (off, why) => off.as_ref() == Some(why),
        };
        if !same {
            *off = Some(why.clone());
            let track = *track;
            self.queue.push(Event::Off { track, at, why });
        }
    }

    /// Returns whether this sound still comes from what the track should record. After a new sample
    /// rate, the open input goes on with that one, and its sound would be too fast or too slow.
    fn hear(&mut self, id: u64, at: HostTime, samples: &[f32]) -> bool {
        self.waiting.fetch_sub(1, Ordering::Relaxed);
        // Sound of an input that has closed is of no use.
        for index in 0..self.tracks.len() {
            let track = self.tracks[index].track;
            let next = &self.tracks[index].next;
            if next.as_ref().is_some_and(|next| next.id == id) {
                self.take_over(index, at);
            }
            let Channel { input, watch, .. } = &mut self.tracks[index];
            if let Some(input) = input
                && input.id == id
            {
                if self.inputs.current(track) != input.device {
                    return false;
                }
                if track == Track::System {
                    let Some((time, samples)) = input.timeline.clip(at, samples) else {
                        continue;
                    };
                    match watch.hear(time, samples) {
                        Verdict::Wait => continue,
                        Verdict::Keep(silence) => self.keep_silence(index, silence),
                    }
                }
                let Some(input) = &mut self.tracks[index].input else {
                    continue;
                };
                let pieces = input.timeline.hear(at, samples);
                self.give(index, pieces);
            }
        }
        true
    }

    fn keep_silence(&mut self, index: usize, silence: Vec<Range<HostTime>>) {
        for time in silence {
            if let Some(input) = &mut self.tracks[index].input {
                let pieces = input.timeline.hear_silence(time);
                self.give(index, pieces);
            }
        }
    }

    fn give(&mut self, index: usize, pieces: Vec<Piece>) {
        let Channel {
            track, input, off, ..
        } = &mut self.tracks[index];
        let track = *track;
        let Some(input) = input else { return };
        for piece in pieces {
            let (at, samples) = match piece {
                Piece::Sound { at, samples } => (at, samples),
                Piece::Missing { from, to } => {
                    self.queue.push(Event::Dropped { track, from, to });
                    continue;
                }
            };
            if !std::mem::replace(&mut input.is_on, true) {
                *off = None;
                let input = input.name.clone();
                self.queue.push(Event::On { track, at, input });
            }
            let buffer = Buffer { track, at, samples };
            if buffer.peak() > QUIET {
                input.quiet_since = None;
                if std::mem::take(&mut input.silent) {
                    self.queue.push(Event::Heard { track, at });
                }
            } else {
                let since = *input.quiet_since.get_or_insert(at);
                if !input.silent && buffer.end() - since >= SILENCE {
                    input.silent = true;
                    self.queue.push(Event::Silent { track, since });
                }
            }
            self.queue.push(Event::Audio(buffer));
        }
    }
}

impl Input {
    /// Why this input is of no more use. `device` is what a new one would open.
    /// `end` is that of the latest sound until `now`.
    fn fault(&self, device: Option<u64>, end: Option<HostTime>, now: HostTime) -> Option<Why> {
        let (last, limit) = match end {
            Some(end) => (end, STALLED),
            None => (self.opened, SLOW_START),
        };
        let name = &self.name;
        if device.is_none() {
            Some(Why::Lost(format!("{name} was disconnected")))
        } else if device != self.device {
            Some(Why::InputChanged)
        } else if now - last > limit {
            Some(Why::Lost(format!("{name} stopped sending sound")))
        } else {
            None
        }
    }
}

impl Mail {
    /// The next message, or `None` if none comes in this time.
    fn next(&mut self, wait: Duration) -> Option<Message> {
        let later = self.later.pop_front();
        later.or_else(|| self.received.recv_timeout(wait).ok())
    }

    /// When the user ended this track with a command that is still to do.
    fn next_end(&self, track: Track) -> Option<HostTime> {
        self.later.iter().find_map(|message| match message {
            Message::User(command, at) if command.ends(track) => Some(*at),
            _ => None,
        })
    }

    /// All sound of this input that has arrived. The rest stays in its order, or the sound of the
    /// other input would get ahead of a pause.
    fn sound_of(&mut self, id: u64) -> Vec<(HostTime, Vec<f32>)> {
        let mut sound = Vec::new();
        self.later.extend(self.received.try_iter());
        for message in std::mem::take(&mut self.later) {
            match message {
                Message::Sound { input, at, samples } if input == id => sound.push((at, samples)),
                other => self.later.push_back(other),
            }
        }
        sound
    }
}
