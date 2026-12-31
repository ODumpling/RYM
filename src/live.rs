//! Text while the audio still comes: a preview of a dictation, or the transcript of a long meeting.
//!
//! Whisper reads a whole clip at once. So [`Live`] keeps a window of the newest audio. The caller can
//! read all of it again whenever it has grown, which gives the text that can still change. The window
//! ends at a pause. Its last reading is stable, and the next window starts in that pause, so no word is
//! in two windows. Only who speaks for 15 s without a gap can have a word cut in half. `docs/live.md` has the measurements behind this.
//!
//! Audio is dropped unread only if it is soft and even, which speech never is. Whether there are words
//! in the rest is for Whisper to say.

use std::collections::VecDeque;
use std::time::Duration;

use anyhow::Result;

use crate::audio::Clip;

/// A part of the transcript, usually a sentence or a phrase.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub start: Duration,
    pub end: Duration,
    pub text: String,
}

/// What became stable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Update {
    /// New text that never changes and never comes again, in order.
    pub stable: Vec<Segment>,
    /// All audio before this time is in stable segments, or holds no speech. To go on after an error
    /// or a restart, make a new `Live` and feed it the audio from here.
    pub settled: Duration,
}

const RATE: usize = Clip::RATE as usize;
/// The samples in 30 ms. All lengths below are in frames.
const FRAME: usize = RATE * 3 / 100;
const SECOND: usize = RATE / FRAME;

/// A pause that ends a window.
const PAUSE: usize = SECOND * 7 / 10;
/// From this length on, a shorter pause does, such as one between two sentences.
const LONG: usize = 10 * SECOND;
const SHORT_PAUSE: usize = SECOND / 4;
/// At this length the window ends where it is quietest, but only in its last part.
const LONGEST: usize = 15 * SECOND;
const LAST_PART: usize = 5 * SECOND;
/// How much of a pause stays with the speech before it.
const MARGIN: usize = SECOND / 5;
/// The most audio to add before the next look for a pause. With `LONGEST`, it limits the memory.
const PIECE: usize = SECOND / 2;
// A window that starts with a piece cannot end with it, so a piece has `read` called once at most.
const _: () = assert!(PIECE < PAUSE);

/// A larger difference between the clock and the number of samples is a gap.
const MAX_DRIFT: Duration = Duration::from_millis(50);

/// The power of a frame of speech, compared to the background: 6 dB. A pause is below it.
const RISE: f32 = 4.0;
/// From -40 dB of full scale on, it can be speech whatever the background is. Speech from a video call
/// can be so even that it seems to be background itself.
const LOUD: f32 = 1e-4;
/// A soft click is shorter.
const MIN_LOUD_FRAMES: usize = 6;
/// Knows the background from the last 30 s, because a short window can be all speech.
const BACKGROUND: usize = 30 * SECOND;

/// Holds at most 16 s of audio, for any length of recording.
#[derive(Default)]
pub struct Live {
    window: Vec<f32>,
    /// The time of its first sample.
    start: Duration,
    /// How many samples came before it.
    passed: u64,
    /// The power of each complete frame of the window.
    power: Vec<f32>,
    /// The power of the last frames, also of those before the window.
    background: VecDeque<f32>,
    /// The last reading of the unfinished window, and the number of frames then.
    provisional: (usize, Vec<Segment>),
    /// No later segment starts before this.
    earliest: Duration,
}

impl Live {
    /// With no more samples than this at once, `feed` calls `read` once at most.
    pub const PIECE: usize = PIECE * FRAME;

    /// Adds mono samples at [`Clip::RATE`] that were recorded from `at` on, for one source of sound.
    ///
    /// `read` returns the segments of the samples it gets, with times from their start. It runs once
    /// for each window that ends, usually for none. A gap before `at` ends the window. The clock of
    /// `at` may drift from the number of samples. After an error from `read`, see [`Update::settled`].
    pub fn feed(
        &mut self,
        at: Duration,
        samples: &[f32],
        mut read: impl FnMut(&[f32]) -> Result<Vec<Segment>>,
    ) -> Result<Update> {
        let mut stable = Vec::new();
        if at.abs_diff(self.end()) > MAX_DRIFT {
            stable = self.end_audio(&mut read)?;
            self.start = at;
        } else {
            self.start = (self.start + at).saturating_sub(self.end());
        }
        for piece in samples.chunks(Self::PIECE) {
            self.add(piece);
            self.skip_silence();
            if let Some(end) = self.pause() {
                stable.extend(self.read_stable(end * FRAME, &mut read)?);
                self.drop_first(end);
                self.skip_silence();
            }
        }
        Ok(Update {
            stable,
            settled: self.start,
        })
    }

    /// All the text after the stable text. It can still change, and replaces what this returned
    /// before. It calls `read` at most once, and not at all if there was only silence since. So a slow
    /// caller gets fewer updates, and never a queue.
    pub fn provisional(
        &mut self,
        read: impl FnOnce(&[f32]) -> Result<Vec<Segment>>,
    ) -> Result<&[Segment]> {
        let threshold = self.silence();
        let new = &self.power[self.provisional.0..];
        if self.has_speech() && new.iter().any(|&power| power > threshold) {
            let text = read(&self.window)?;
            self.provisional = (self.power.len(), self.place(text, self.window.len()));
        }
        Ok(&self.provisional.1)
    }

    /// Makes everything stable, at the end of the audio or of a stretch of it. `feed` can go on later.
    pub fn finish(
        &mut self,
        mut read: impl FnMut(&[f32]) -> Result<Vec<Segment>>,
    ) -> Result<Update> {
        Ok(Update {
            stable: self.end_audio(&mut read)?,
            settled: self.start,
        })
    }

    /// As in the last [`Update`], also after an error: the audio that `read` failed on starts here.
    pub fn settled(&self) -> Duration {
        self.start
    }

    /// How many samples `feed` got before that time. The clock can drift, so only this number says
    /// exactly where to go on.
    pub fn passed(&self) -> u64 {
        self.passed
    }

    fn end(&self) -> Duration {
        self.start + time(self.window.len())
    }

    fn add(&mut self, samples: &[f32]) {
        self.window.extend_from_slice(samples);
        let (frames, _) = self.window[self.power.len() * FRAME..].as_chunks::<FRAME>();
        for frame in frames {
            let power = frame.iter().map(|s| s * s).sum::<f32>() / FRAME as f32;
            self.power.push(power);
            if self.background.len() == BACKGROUND {
                self.background.pop_front();
            }
            self.background.push_back(power);
        }
    }

    /// A pause is not louder than this. Speech is, but with noise only in part.
    fn threshold(&self) -> f32 {
        // After a loud voice without pauses, only the window shows how quiet it is behind a soft one.
        let before = background(self.background.iter().copied());
        before.min(background(self.power.iter().copied())) * RISE
    }

    /// There is no speech that is not louder than this.
    fn silence(&self) -> f32 {
        self.threshold().min(LOUD)
    }

    fn has_speech(&self) -> bool {
        let silence = self.silence();
        let loud = self.power.iter().filter(|&&power| power > silence);
        loud.count() >= MIN_LOUD_FRAMES || self.power.iter().any(|&power| power > LOUD)
    }

    /// Moves the start of the window to shortly before the first sound in it. Nothing else is dropped
    /// unread, so no word is lost if a pause was soft speech after all.
    fn skip_silence(&mut self) {
        let silence = self.silence();
        let quiet = self.power.iter().take_while(|&&power| power <= silence);
        let silent = quiet.count();
        // Without a background to compare with, the soft start of a word looks silent too.
        if silent > SECOND {
            self.drop_first(silent - SECOND / 2);
        }
    }

    /// The frame at which the window can end now, and the next one can start.
    fn pause(&self) -> Option<usize> {
        if !self.has_speech() {
            // Soft clicks must not hold the window open.
            return (self.power.len() >= LONG).then(|| self.power.len() - MARGIN);
        }
        let threshold = self.threshold();
        let long = self.power.len() >= LONG;
        let least = if long { SHORT_PAUSE } else { PAUSE };
        let mut end = 0;
        let mut last = None;
        for run in self
            .power
            .chunk_by(|a, b| (*a > threshold) == (*b > threshold))
        {
            let start = end;
            end += run.len();
            if run[0] <= threshold && run.len() >= least && start >= MIN_LOUD_FRAMES {
                last = Some((start, end));
            }
        }
        if let Some((start, end)) = last {
            return Some(start + MARGIN.min((end - start) / 2));
        }
        if self.power.len() < LONGEST {
            return None;
        }
        // The frames around it count too, because one within a word can be as quiet as a gap.
        let around = |frame: usize| {
            let near = self.power[frame - 3..=frame + 3].iter();
            let weights = [1.0, 2.0, 3.0, 4.0, 3.0, 2.0, 1.0];
            near.zip(weights)
                .map(|(power, weight)| power * weight)
                .sum::<f32>()
        };
        let frames = self.power.len() - LAST_PART..self.power.len() - 3;
        frames.min_by(|&a, &b| around(a).total_cmp(&around(b)))
    }

    /// Ends the window where the audio ends.
    fn end_audio(
        &mut self,
        read: &mut impl FnMut(&[f32]) -> Result<Vec<Segment>>,
    ) -> Result<Vec<Segment>> {
        let stable = self.read_stable(self.window.len(), read)?;
        self.start = self.end();
        self.passed += self.window.len() as u64;
        self.window.clear();
        self.power.clear();
        self.provisional = Default::default();
        Ok(stable)
    }

    /// Reads the first samples of the window for the last time.
    fn read_stable(
        &mut self,
        samples: usize,
        read: &mut impl FnMut(&[f32]) -> Result<Vec<Segment>>,
    ) -> Result<Vec<Segment>> {
        if samples == 0 || !self.has_speech() {
            return Ok(Vec::new());
        }
        let text = read(&self.window[..samples])?;
        let stable = self.place(text, samples);
        self.earliest = stable.last().map_or(self.earliest, |last| last.end);
        Ok(stable)
    }

    fn drop_first(&mut self, frames: usize) {
        self.window.drain(..frames * FRAME);
        self.power.drain(..frames);
        self.start += time(frames * FRAME);
        self.passed += (frames * FRAME) as u64;
        self.provisional = Default::default();
    }

    /// Gives segments of the window their time in the recording. Whisper can put an end after the
    /// audio, or a start before the end of the segment before it.
    fn place(&self, segments: Vec<Segment>, samples: usize) -> Vec<Segment> {
        let limit = self.start + time(samples);
        let limit = limit.max(self.earliest);
        let mut earliest = self.earliest;
        let place = |segment: Segment| {
            let start = (self.start + segment.start).clamp(earliest, limit);
            earliest = (self.start + segment.end).clamp(start, limit);
            Segment {
                start,
                end: earliest,
                text: segment.text,
            }
        };
        segments.into_iter().map(place).collect()
    }
}

/// The power that a tenth of the frames do not reach. A muted input has none at all, which says
/// nothing about the background.
fn background(power: impl Iterator<Item = f32>) -> f32 {
    let mut power: Vec<f32> = power.filter(|&power| power > 0.0).collect();
    let tenth = power.len() / 10;
    if power.is_empty() {
        return 0.0;
    }
    *power.select_nth_unstable_by(tenth, f32::total_cmp).1
}

fn time(samples: usize) -> Duration {
    Duration::from_nanos(samples as u64 * 1_000_000_000 / RATE as u64)
}
