//! Transcribes a meeting from the disk, while it records or later.
//!
//! The audio on the disk is the queue. A slow model falls behind, and nothing grows in memory. The
//! database says how far each track is, in the same step as it gets the text until there. So another
//! process can go on from there, and gets no text twice.

use std::time::Duration;

use anyhow::{Result, bail};

use super::record::Settled;
use super::{Missing, Record, State, time};
use crate::live::{self, Live};
use crate::meeting::Track;

/// What was heard in one window of a [`Live`].
pub struct Heard {
    pub segments: Vec<live::Segment>,
    /// Whether somebody clearly speaks there, see [`Segment::unclear`](super::Segment::unclear).
    pub is_clear: bool,
}

/// Reads one window. `None` means that the transcript must stop now, and that this
/// window was not read. After an error, the same window comes once more, and is missing if it fails
/// again.
pub type Read<'a> = dyn FnMut(&[f32]) -> Result<Option<Heard>> + 'a;

/// Silence has no text to save. This much of it is read again at most.
const SETTLE: Duration = Duration::from_secs(10);

/// What a step did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// There may be more to do at once.
    Read,
    /// The meeting still records, and all sound so far was used.
    Waiting,
    /// `Read` said so. To go on, make a new [`Transcript`].
    Stopped,
    /// All sound was used, and the meeting does not record any more.
    Finished,
}

pub struct Transcript {
    record: Record,
    heads: Vec<Head>,
}

/// How far a track is.
struct Head {
    track: Track,
    live: Live,
    /// The first sample that `live` got, and the next one for it.
    first: u64,
    next: u64,
    /// The end of the last sound that `live` got.
    heard: Duration,
    /// As in the database.
    settled: Duration,
    finished: bool,
}

enum Outcome {
    /// Each with whether it is unclear.
    Stable(Vec<(live::Segment, bool)>),
    Failed {
        samples: u64,
        why: String,
    },
    Stopped,
}

impl Transcript {
    /// Goes on where the last one stopped.
    pub fn new(record: Record) -> Self {
        Self {
            record,
            heads: Vec::new(),
        }
    }

    pub fn record(&self) -> &Record {
        &self.record
    }

    pub fn into_record(self) -> Record {
        self.record
    }

    /// Reads a little more of the track that is behind. It takes as long as `read` does, at most three
    /// times.
    pub fn step(&mut self, read: &mut Read) -> Result<Step> {
        // Before looking for sound, because there can be more until the end.
        let records = self.record.state()? == State::Recording;
        for track in self.record.tracks()? {
            if !self.heads.iter().any(|head| head.track == track) {
                self.heads.push(Head::new(&self.record, track)?);
            }
        }
        self.heads.sort_by_key(|head| head.heard);
        for head in &mut self.heads {
            let outcome = match self.record.sound(head.track, head.next, Live::PIECE)? {
                Some((at, samples)) => {
                    head.next += samples.len() as u64;
                    head.heard = at + time(samples.len() as u64);
                    ask(&mut head.live, read, |live, read| {
                        live.feed(at, &samples, read)
                    })
                }
                None if records || head.finished => continue,
                None => {
                    head.finished = true;
                    ask(&mut head.live, read, |live, read| live.finish(read))
                }
            };
            return head.settle(&self.record, outcome);
        }
        Ok(if records {
            Step::Waiting
        } else {
            Step::Finished
        })
    }

    /// Reads all missing parts again. One that fails again stays missing.
    pub fn retry(&self, read: &mut Read) -> Result<Step> {
        for missing in self.record.missing()? {
            // Exactly the window that failed. A new `Live` could divide the sound in another way, or
            // take a soft voice for silence, because it does not know the background.
            let mut window = Vec::new();
            while (window.len() as u64) < missing.samples {
                let first = missing.first + window.len() as u64;
                let most = missing.samples as usize - window.len();
                match self.record.sound(missing.track, first, most)? {
                    Some((_, samples)) => window.extend(samples),
                    None => bail!("the audio of a missing part is not there"),
                }
            }
            match read(&window).or_else(|_| read(&window)) {
                Ok(Some(Heard { segments, is_clear })) => {
                    let place = |time| (missing.start + time).min(missing.end);
                    let segments = segments.into_iter().map(|segment| {
                        let segment = live::Segment {
                            start: place(segment.start),
                            end: place(segment.end),
                            text: segment.text,
                        };
                        (segment, !is_clear)
                    });
                    self.record.found(&missing, &segments.collect::<Vec<_>>())?;
                }
                Ok(None) => return Ok(Step::Stopped),
                Err(_) => {}
            }
        }
        Ok(Step::Finished)
    }
}

impl Head {
    fn new(record: &Record, track: Track) -> Result<Self> {
        let Settled { time, passed } = record.settled(track)?;
        Ok(Self {
            track,
            live: Live::default(),
            first: passed,
            next: passed,
            heard: time,
            settled: time,
            finished: false,
        })
    }

    fn settle(&mut self, record: &Record, outcome: Outcome) -> Result<Step> {
        let settled = Settled {
            time: self.live.settled().max(self.settled),
            passed: self.first + self.live.passed(),
        };
        match outcome {
            Outcome::Stopped => return Ok(Step::Stopped),
            Outcome::Stable(stable) => {
                let silence = settled.time - self.settled;
                if !stable.is_empty() || self.finished || silence >= SETTLE {
                    record.settle(self.track, settled, &stable, None)?;
                    self.settled = settled.time;
                }
            }
            Outcome::Failed { samples, why } => {
                let after = Settled {
                    time: settled.time + time(samples),
                    passed: settled.passed + samples,
                };
                let missing = Missing {
                    track: self.track,
                    start: settled.time,
                    end: after.time,
                    first: settled.passed,
                    samples,
                    why,
                };
                record.settle(self.track, after, &[], Some(&missing))?;
                *self = Self::new(record, self.track)?;
            }
        }
        Ok(Step::Read)
    }
}

/// Has `live` read what it needs, and tells an error from a stop. `feed` must read one window at most,
/// because an error would lose the text of the one before it.
fn ask(
    live: &mut Live,
    read: &mut Read,
    feed: impl FnOnce(
        &mut Live,
        &mut dyn FnMut(&[f32]) -> Result<Vec<live::Segment>>,
    ) -> Result<live::Update>,
) -> Outcome {
    let mut failed = None;
    let mut unclear = Vec::new();
    let mut once = |samples: &[f32]| match read(samples).or_else(|_| read(samples)) {
        Ok(Some(Heard { segments, is_clear })) => {
            // `live` returns as many segments, in the same order.
            unclear.extend(segments.iter().map(|_| !is_clear));
            Ok(segments)
        }
        Ok(None) => bail!("stopped"),
        Err(error) => {
            failed = Some((samples.len() as u64, format!("{error:#}")));
            Err(error)
        }
    };
    match feed(live, &mut once) {
        Ok(update) => Outcome::Stable(update.stable.into_iter().zip(unclear).collect()),
        Err(_) => match failed {
            Some((samples, why)) => Outcome::Failed { samples, why },
            None => Outcome::Stopped,
        },
    }
}
