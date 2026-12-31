//! Turns what one input hears into pieces of time without a hole.

use std::ops::Range;
use std::time::Duration;

use anyhow::Result;
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

use super::{HostTime, JITTER};
use crate::audio::Clip;

#[derive(Debug, PartialEq)]
pub enum Piece {
    Sound { at: HostTime, samples: Vec<f32> },
    Missing { from: HostTime, to: HostTime },
}

/// The time that one input covers. Sound outside of it is left out, to the sample.
pub struct Timeline {
    rate: u32,
    start: HostTime,
    stop: Option<HostTime>,
    /// The end of the sound so far.
    end: Option<HostTime>,
    resampler: Resample,
}

impl Timeline {
    pub fn new(rate: u32, start: HostTime) -> Result<Self> {
        Ok(Self {
            rate,
            start,
            stop: None,
            end: None,
            resampler: Resample::new(rate)?,
        })
    }

    /// Takes over from another input, whose sound went to `end`.
    pub fn go_on_from(&mut self, end: HostTime) {
        self.start = end;
        self.end = Some(end);
    }

    /// Hears zeros for this time.
    pub fn hear_silence(&mut self, time: Range<HostTime>) -> Vec<Piece> {
        let count = ((time.end - time.start).as_secs_f64() * f64::from(self.rate)).round() as usize;
        let zeros = vec![0.0; self.rate as usize / 10];
        let mut pieces = Vec::new();
        for first in (0..count).step_by(zeros.len()) {
            let rest = zeros.len().min(count - first);
            pieces.extend(self.hear(time.start + self.length(first), &zeros[..rest]));
        }
        pieces
    }

    pub fn end_at(&mut self, stop: HostTime) {
        self.stop = Some(stop);
    }

    /// The end of the sound so far, or `None` if there was none.
    pub fn end(&self) -> Option<HostTime> {
        self.end
    }

    pub fn hear(&mut self, at: HostTime, samples: &[f32]) -> Vec<Piece> {
        let Some((time, samples)) = self.clip(at, samples) else {
            return Vec::new();
        };
        let at = time.start;
        let mut pieces = Vec::new();
        if let Some(end) = self.end
            && at - end > JITTER
        {
            pieces = self.finish();
            pieces.push(Piece::Missing { from: end, to: at });
        }
        self.end = Some(time.end);
        pieces.extend(self.resampler.hear(at, samples));
        pieces
    }

    /// What the resampler still holds. More sound can follow.
    pub fn finish(&mut self) -> Vec<Piece> {
        self.resampler.finish()
    }

    /// The part of this sound that `hear` would take, and its time.
    pub fn clip<'a>(
        &self,
        at: HostTime,
        samples: &'a [f32],
    ) -> Option<(Range<HostTime>, &'a [f32])> {
        let kept = self.kept(at, samples.len());
        let time = at + self.length(kept.start)..at + self.length(kept.end);
        (!kept.is_empty()).then(|| (time, &samples[kept]))
    }

    /// The samples from the start to the stop that are not there yet.
    fn kept(&self, at: HostTime, count: usize) -> Range<usize> {
        // The clock can step back a little, but only a larger step repeats sound.
        let start = match self.end {
            Some(end) if end - at > JITTER => end,
            _ => self.start,
        };
        let index = |time: HostTime, round: fn(f64) -> f64| {
            let samples = round((time - at).as_secs_f64() * f64::from(self.rate));
            (samples as usize).min(count)
        };
        let first = index(start, f64::ceil);
        let last = self.stop.map_or(count, |stop| index(stop, f64::floor));
        first..last.max(first)
    }

    fn length(&self, samples: usize) -> Duration {
        length(samples, self.rate)
    }
}

fn length(samples: usize, rate: u32) -> Duration {
    Duration::from_nanos(samples as u64 * 1_000_000_000 / u64::from(rate))
}

/// Resamples to [`Clip::RATE`] and knows the time of each sample that comes out.
struct Resample {
    rate: u32,
    resampler: Fft<f32>,
    /// Sound that does not fill a chunk yet.
    rest: Vec<f32>,
    /// Counted since the last `finish`.
    heard: usize,
    given: usize,
    /// Samples of the filter's delay that are still to come out.
    delay: usize,
    /// The start of the latest sound, and the number of samples before it.
    latest: (HostTime, usize),
}

impl Resample {
    fn new(rate: u32) -> Result<Self> {
        let chunk = rate as usize / 10;
        let resampler = Fft::new(
            rate as usize,
            Clip::RATE as usize,
            chunk,
            1,
            FixedSync::Input,
        )?;
        Ok(Self {
            rate,
            delay: resampler.output_delay(),
            resampler,
            rest: Vec::new(),
            heard: 0,
            given: 0,
            latest: Default::default(),
        })
    }

    fn hear(&mut self, at: HostTime, samples: &[f32]) -> Option<Piece> {
        self.latest = (at, self.heard);
        self.heard += samples.len();
        self.rest.extend_from_slice(samples);
        let resampled = self.process();
        self.piece(resampled)
    }

    /// Everything until now, and starts over.
    fn finish(&mut self) -> Vec<Piece> {
        let wanted = self.heard * Clip::RATE as usize / self.rate as usize - self.given;
        let mut resampled = Vec::new();
        while resampled.len() < wanted {
            let chunk = self.resampler.input_frames_next();
            self.rest
                .resize(self.rest.len().max(1).next_multiple_of(chunk), 0.0);
            resampled.extend(self.process());
        }
        resampled.truncate(wanted);
        let piece = self.piece(resampled);
        self.resampler.reset();
        self.rest.clear();
        self.delay = self.resampler.output_delay();
        (self.heard, self.given) = (0, 0);
        piece.into_iter().collect()
    }

    fn process(&mut self) -> Vec<f32> {
        let mut resampled = Vec::new();
        let mut done = 0;
        loop {
            let chunk = self.resampler.input_frames_next();
            let Some(input) = self.rest.get(done..done + chunk) else {
                break;
            };
            let input = InterleavedSlice::new(input, 1, chunk).expect("one channel of this length");
            let output = self.resampler.process(&input, None);
            resampled.extend(output.expect("a chunk of the right size").take_data());
            done += chunk;
        }
        self.rest.drain(..done);
        let late = self.delay.min(resampled.len());
        self.delay -= late;
        resampled.drain(..late);
        resampled
    }

    fn piece(&mut self, samples: Vec<f32>) -> Option<Piece> {
        if samples.is_empty() {
            return None;
        }
        let (at, before) = self.latest;
        let first = length(self.given, Clip::RATE);
        let latest = length(before, self.rate);
        let at =
            HostTime((at.0 + first.as_nanos() as u64).saturating_sub(latest.as_nanos() as u64));
        self.given += samples.len();
        Some(Piece::Sound { at, samples })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    const START: HostTime = HostTime(5_000_000_000);

    fn after(ms: u64) -> HostTime {
        START + Duration::from_millis(ms)
    }

    /// A tone that is `ms` long and starts loud.
    fn tone(ms: u64, rate: u32) -> Vec<f32> {
        let step = 440.0 * std::f32::consts::TAU / rate as f32;
        let count = ms as usize * rate as usize / 1000;
        (0..count).map(|i| (i as f32 * step).cos()).collect()
    }

    /// Hears the sound from `at` in buffers of 10 ms.
    fn hear(timeline: &mut Timeline, at: HostTime, samples: &[f32]) -> Vec<Piece> {
        let size = timeline.rate as usize / 100;
        let buffers = samples.chunks(size).enumerate();
        buffers
            .flat_map(|(i, buffer)| timeline.hear(at + timeline.length(i * size), buffer))
            .collect()
    }

    fn samples(pieces: &[Piece]) -> Vec<f32> {
        let mut all = Vec::new();
        for piece in pieces {
            if let Piece::Sound { samples, .. } = piece {
                all.extend_from_slice(samples);
            }
        }
        all
    }

    fn loudness(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn sound_keeps_its_time_and_length_at_every_rate() {
        for rate in [8_000, 16_000, 24_000, 44_100, 48_000, 96_000] {
            let mut timeline = Timeline::new(rate, START).unwrap();
            let mut pieces = hear(&mut timeline, after(0), &tone(1234, rate));
            pieces.extend(timeline.finish());
            let mut next = START;
            for piece in &pieces {
                let Piece::Sound { at, samples } = piece else {
                    panic!("{rate}: {piece:?}");
                };
                let off = at.0.abs_diff(next.0);
                assert!(off < 100_000, "{rate}: {off} ns off");
                next = *at + length(samples.len(), Clip::RATE);
            }
            let heard = samples(&pieces);
            assert!(
                heard.len().abs_diff(1234 * 16) <= 1,
                "{rate}: {}",
                heard.len()
            );
            // Nothing moved. The delay of the filter is off by up to 21 µs at some rates, and it rings at both ends of the tone.
            let expected = tone(1234, Clip::RATE);
            let inside = 800..heard.len() - 800;
            for i in inside {
                let off = (heard[i] - expected[i]).abs();
                assert!(off < 0.07, "{rate}: sample {i} is {off} off");
            }
        }
    }

    #[test]
    fn sound_outside_the_recorded_time_is_left_out_to_the_sample() {
        let mut timeline = Timeline::new(RATE, after(105)).unwrap();
        // Loud until 105 ms and from 215 ms on, and silent between.
        let mut sound = vec![1.0; 48 * 400];
        sound[48 * 105..48 * 215].fill(0.0);
        assert!(hear(&mut timeline, after(0), &sound[..48 * 100]).is_empty());
        timeline.end_at(after(215));
        let mut pieces = hear(&mut timeline, after(100), &sound[48 * 100..]);
        pieces.extend(timeline.finish());
        let heard = samples(&pieces);
        assert_eq!(heard.len(), 110 * 16);
        assert!(heard.iter().all(|sample| *sample == 0.0));
        assert_eq!(timeline.end(), Some(after(215)));
    }

    #[test]
    fn a_hole_is_reported_with_its_time() {
        let mut timeline = Timeline::new(RATE, START).unwrap();
        let sound = tone(500, RATE);
        let mut pieces = hear(&mut timeline, after(0), &sound[..48 * 150]);
        pieces.extend(hear(&mut timeline, after(220), &sound[48 * 220..]));
        pieces.extend(timeline.finish());
        let hole = Piece::Missing {
            from: after(150),
            to: after(220),
        };
        let at = pieces.iter().position(|piece| *piece == hole).unwrap();
        let (before, later) = pieces.split_at(at);
        assert_eq!(samples(before).len(), 150 * 16);
        assert_eq!(samples(later).len(), 280 * 16);
        assert!(matches!(&later[1], Piece::Sound { at, .. } if *at == after(220)));
        assert!((loudness(&samples(later)) - 0.707).abs() < 0.02);
    }

    #[test]
    fn a_clock_that_wobbles_loses_and_repeats_nothing() {
        let mut timeline = Timeline::new(RATE, START).unwrap();
        let mut pieces = Vec::new();
        for (i, buffer) in tone(1000, RATE).chunks(480).enumerate() {
            let wobble = Duration::from_millis([0, 3, 1, 4][i % 4]);
            pieces.extend(timeline.hear(after(i as u64 * 10) + wobble, buffer));
        }
        pieces.extend(timeline.finish());
        assert_eq!(samples(&pieces).len(), 1000 * 16);
        assert!(
            !pieces
                .iter()
                .any(|piece| matches!(piece, Piece::Missing { .. }))
        );
    }

    #[test]
    fn sound_that_comes_twice_is_kept_once() {
        let mut timeline = Timeline::new(RATE, START).unwrap();
        let sound = tone(300, RATE);
        let mut pieces = hear(&mut timeline, after(0), &sound[..48 * 200]);
        pieces.extend(hear(&mut timeline, after(100), &sound[48 * 100..]));
        pieces.extend(timeline.finish());
        assert_eq!(samples(&pieces).len(), 300 * 16);
        assert_eq!(timeline.end(), Some(after(300)));
    }
}
