//! What the network hears: how loud each of 128 pitch bands is, every 10 ms.

use std::sync::Arc;

use realfft::{RealFftPlanner, RealToComplex};

use super::math;

pub const BANDS: usize = 128;
/// Samples between two frames.
pub const STEP: usize = 160;
const WINDOW: usize = 400;
const FFT: usize = 512;
pub const BINS: usize = FFT / 2 + 1;
const EMPHASIS: f32 = 0.97;
/// Keeps the logarithm of silence finite. It is what the network was trained with.
const FLOOR: f32 = 1.0 / (1 << 24) as f32;

pub struct Mel {
    /// For each band, how much each frequency counts.
    filters: Vec<f32>,
    window: Vec<f32>,
    fft: Arc<dyn RealToComplex<f32>>,
    /// The samples from the start of the next frame on, with the high frequencies raised.
    samples: Vec<f32>,
    last: f32,
}

impl Mel {
    pub fn new(filters: Vec<f32>) -> Self {
        let angle = |index: usize| index as f32 * std::f32::consts::TAU / (WINDOW - 1) as f32;
        Self {
            filters,
            window: (0..WINDOW)
                .map(|index| 0.5 - 0.5 * angle(index).cos())
                .collect(),
            fft: RealFftPlanner::new().plan_fft_forward(FFT),
            // The first frame is around the first sample.
            samples: vec![0.0; FFT / 2],
            last: 0.0,
        }
    }

    /// Appends the frames that are complete now.
    pub fn feed(&mut self, samples: &[f32], frames: &mut Vec<f32>) {
        for sample in samples {
            self.samples.push(sample - EMPHASIS * self.last);
            self.last = *sample;
        }
        self.compute(frames);
    }

    /// Appends the frames that reach over the end.
    pub fn finish(&mut self, frames: &mut Vec<f32>) {
        // The last frame is around a sample, at least a step before the end.
        self.samples
            .resize(self.samples.len() + FFT / 2 - STEP, 0.0);
        self.compute(frames);
    }

    fn compute(&mut self, frames: &mut Vec<f32>) {
        let count = (self.samples.len() + STEP).saturating_sub(FFT) / STEP;
        let mut power = Vec::with_capacity(count * BINS);
        let mut input = self.fft.make_input_vec();
        let mut output = self.fft.make_output_vec();
        for frame in 0..count {
            input.fill(0.0);
            let margin = (FFT - WINDOW) / 2;
            let samples = &self.samples[frame * STEP + margin..];
            for ((to, sample), window) in input[margin..].iter_mut().zip(samples).zip(&self.window)
            {
                *to = sample * window;
            }
            self.fft
                .process(&mut input, &mut output)
                .expect("the buffers are of the right size");
            power.extend(output.iter().map(|bin| bin.norm_sqr()));
        }
        self.samples.drain(..count * STEP);
        let start = frames.len();
        frames.resize(start + count * BANDS, 0.0);
        math::multiply_rows(&power, &self.filters, BINS, &mut frames[start..]);
        for band in &mut frames[start..] {
            *band = (*band + FLOOR).ln();
        }
    }
}
