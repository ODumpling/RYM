use std::time::Duration;

use anyhow::Result;

use super::{Record, TRACKS};
use crate::audio::Clip;
use crate::meeting::Track;

const RATE: usize = Clip::RATE as usize;

/// A track on the clock of the meeting. Its samples have their own, because it can have gaps, and
/// devices do not run at the same speed.
pub struct Tape<'a> {
    record: &'a Record,
    /// `None` if it never recorded.
    track: Option<Track>,
    /// The next sample to read.
    next: u64,
    /// What was read and not played yet, and its place.
    rest: (usize, Vec<f32>),
}

impl<'a> Tape<'a> {
    /// The microphone and the system audio, to play from this time on.
    pub fn both(record: &'a Record, start: Duration) -> Result<[Self; 2]> {
        let recorded = record.tracks()?;
        let tape = |track| -> Result<Self> {
            let track = Some(track).filter(|track| recorded.contains(track));
            Ok(Self {
                record,
                track,
                next: track.map_or(Ok(0), |track| record.sample_at(track, start))?,
                rest: (0, Vec::new()),
            })
        };
        let [microphone, system] = TRACKS.map(tape);
        Ok([microphone?, system?])
    }

    /// Fills `sound` with what was heard from the sample `start` of the meeting on, and with silence
    /// where the track has no sound. Never goes back.
    pub fn play(&mut self, start: usize, sound: &mut [f32]) -> Result<()> {
        sound.fill(0.0);
        let Some(track) = self.track else {
            return Ok(());
        };
        let end = start + sound.len();
        loop {
            let (at, samples) = &self.rest;
            let from = start.max(*at);
            let until = end.min(at + samples.len());
            if from < until {
                sound[from - start..until - start].copy_from_slice(&samples[from - at..until - at]);
            }
            if at + samples.len() > end {
                return Ok(());
            }
            let Some((at, samples)) = self.record.sound(track, self.next, RATE)? else {
                return Ok(());
            };
            self.next += samples.len() as u64;
            self.rest = ((at.as_secs_f64() * RATE as f64).round() as usize, samples);
        }
    }
}
