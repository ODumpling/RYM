//! Hears a recording of any length with a fixed amount of memory.
//!
//! The network hears about 30 s at a time. Before them it always gets the same few seconds of each
//! speaker so far, the most telling ones, so it knows them again after hours.

use std::collections::VecDeque;

use anyhow::Result;

use super::mel::{BANDS, Mel};
use super::network::{Activity, Network, SPEAKERS, STACK, WIDTH};

/// The sizes are in steps of 80 ms, and NVIDIA recommends them for recordings.
const CHUNK: usize = 340;
/// The start of the next chunk, which only helps with this one.
const AHEAD: usize = 40;
/// The last steps, which the network hears again before the next chunk.
const RECENT: usize = 40;
/// How many of these move on to the memory at once.
const MOVED: usize = 300;
/// The memory for the speakers.
const MEMORY: usize = 264;

/// Each speaker has this share of the memory, next to one step of silence.
const SHARE: usize = MEMORY / SPEAKERS - 1;

pub struct Listener<'a> {
    network: &'a Network,
    mel: Mel,
    frames: Vec<f32>,
    recent: VecDeque<Vec<f32>>,
    memory: Vec<Remembered>,
    /// The memory was full once, so it is no longer in the order of time.
    sorted_out: bool,
}

/// A step, and who speaks in it.
#[derive(Clone)]
struct Remembered {
    step: Vec<f32>,
    activity: Activity,
}

impl<'a> Listener<'a> {
    pub fn new(network: &'a Network) -> Result<Self> {
        Ok(Self {
            network,
            mel: network.mel()?,
            frames: Vec::new(),
            recent: VecDeque::new(),
            memory: Vec::new(),
            sorted_out: false,
        })
    }

    /// Adds mono sound at 16 kHz. Returns the next frames of 10 ms once there is enough sound, about
    /// 30 s later.
    pub fn feed(&mut self, samples: &[f32]) -> Vec<Activity> {
        let mut heard = Vec::new();
        // Never more than a chunk at once, however much the caller has.
        for samples in samples.chunks(CHUNK * STACK * super::mel::STEP) {
            self.mel.feed(samples, &mut self.frames);
            while self.frames.len() >= (CHUNK + AHEAD) * STACK * BANDS {
                heard.extend(self.hear(CHUNK * STACK));
            }
        }
        heard
    }

    /// The rest of the frames. No sound can come after this. `None` if `go_on` says no, which is asked
    /// each time that the network hears something.
    pub fn finish(&mut self, go_on: &mut dyn FnMut() -> bool) -> Option<Vec<Activity>> {
        self.mel.finish(&mut self.frames);
        let mut heard = Vec::new();
        while !self.frames.is_empty() {
            if !go_on() {
                return None;
            }
            heard.extend(self.hear(CHUNK * STACK));
        }
        Some(heard)
    }

    /// Hears the next frames, up to so many.
    fn hear(&mut self, frames: usize) -> Vec<Activity> {
        let frames = frames.min(self.frames.len() / BANDS);
        let end = (self.frames.len()).min((frames + AHEAD * STACK) * BANDS);
        let new = self.network.embed(&self.frames[..end]);
        let mut steps = Vec::new();
        self.memory
            .iter()
            .for_each(|kept| steps.extend_from_slice(&kept.step));
        self.recent
            .iter()
            .for_each(|step| steps.extend_from_slice(step));
        steps.extend_from_slice(&new);
        let activity = self.network.listen(&steps);

        let known = self.memory.len() + self.recent.len();
        let heard = activity[known * STACK..][..frames].to_vec();
        let new = new
            .as_chunks::<WIDTH>()
            .0
            .iter()
            .take(frames.div_ceil(STACK));
        self.recent.extend(new.map(|step| step.to_vec()));
        self.remember(&activity);
        self.frames.drain(..frames * BANDS);
        heard
    }

    /// Moves the oldest recent steps to the memory. `activity` starts with that of the memory.
    fn remember(&mut self, activity: &[Activity]) {
        if self.recent.len() <= RECENT {
            return;
        }
        let of_step = |index: usize| {
            let frames = &activity[index * STACK..][..STACK];
            let sum = |speaker: usize| frames.iter().map(|frame| frame[speaker]).sum::<f32>();
            std::array::from_fn(|speaker| sum(speaker) / STACK as f32)
        };
        let before = self.memory.len();
        if !self.sorted_out {
            for (index, kept) in self.memory.iter_mut().enumerate() {
                kept.activity = of_step(index);
            }
        }
        let moved = MOVED.max(self.recent.len() - RECENT).min(self.recent.len());
        let moved = self.recent.drain(..moved).enumerate();
        self.memory.extend(moved.map(|(index, step)| Remembered {
            step,
            activity: of_step(before + index),
        }));
        if self.memory.len() > MEMORY {
            self.sort_out();
        }
    }

    /// Keeps the steps in which each speaker is easiest to know, one speaker after the other.
    fn sort_out(&mut self) {
        let mut chosen: Vec<(f32, usize, usize)> = Vec::new();
        for speaker in 0..SPEAKERS {
            let mut scores = scores(&self.memory, speaker);
            for (share, more) in [(0.75, 2.0), (1.5, 1.0)] {
                let mut best: Vec<usize> = (0..scores.len()).collect();
                best.sort_by(|a, b| scores[*b].total_cmp(&scores[*a]));
                for index in &best[..(SHARE as f32 * share) as usize] {
                    scores[*index] += more * std::f32::consts::LN_2;
                }
            }
            let scores = scores.into_iter().chain([f32::INFINITY]);
            let scores = scores
                .enumerate()
                .filter(|(_, score)| *score > f32::NEG_INFINITY);
            chosen.extend(scores.map(|(index, score)| (score, speaker, index)));
        }
        chosen.sort_by(|a, b| b.0.total_cmp(&a.0));
        chosen.truncate(MEMORY);
        chosen.sort_by_key(|(_, speaker, index)| (*speaker, *index));
        let silence = Remembered {
            step: self.network.silence().to_vec(),
            activity: [0.0; SPEAKERS],
        };
        let kept = chosen.iter().map(|(_, _, index)| self.memory.get(*index));
        let mut kept: Vec<_> = kept.map(|kept| kept.unwrap_or(&silence).clone()).collect();
        kept.resize(MEMORY, silence);
        self.memory = kept;
        self.sorted_out = true;
    }
}

/// How well each step shows this speaker: high if the network is sure and nobody else speaks.
fn scores(memory: &[Remembered], speaker: usize) -> Vec<f32> {
    const LEAST: f32 = 0.25;
    let scores = memory.iter().map(|Remembered { activity, .. }| {
        let sure = activity[speaker];
        if sure <= 0.5 {
            return f32::NEG_INFINITY;
        }
        let alone: f32 = activity
            .iter()
            .map(|other| (1.0 - other).max(LEAST).ln())
            .sum();
        sure.max(LEAST).ln() - (1.0 - sure).max(LEAST).ln() + alone + std::f32::consts::LN_2
    });
    let mut scores: Vec<f32> = scores.collect();
    let clear = scores.iter().filter(|score| **score > 0.0).count();
    if clear >= SHARE / 2 {
        for score in scores.iter_mut().filter(|score| **score <= 0.0) {
            *score = f32::NEG_INFINITY;
        }
    }
    // The newest ones win against equal ones.
    scores
        .iter_mut()
        .skip(MEMORY)
        .for_each(|score| *score += 0.05);
    scores
}
