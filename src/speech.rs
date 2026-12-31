//! Finds out whether anybody speaks. Whisper does not know: it invents words for noise and music, and
//! the default model is as sure of them as of real ones. `docs/meetings.md` has the measurements.

use std::fs;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context, Result};
use whisper_rs::{WhisperVadContext, WhisperVadContextParams};

/// Silero VAD 6.2.0 in the format of whisper.cpp, from <https://huggingface.co/ggml-org/whisper-vad>,
/// SHA-256 `2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987`. The license is next to
/// it.
const MODEL: &[u8] = include_bytes!("../assets/silero-vad/ggml-silero-v6.2.0.bin");

/// The model gives each 32 ms a probability of speech. Noises looked like speech for 2 of them at most,
/// and the shortest words close to a microphone for 10 or more.
const LIKELY: f32 = 0.5;
const LEAST: usize = 4;

pub struct Detector(WhisperVadContext);

impl Detector {
    /// Takes milliseconds.
    pub fn load() -> Result<Self> {
        static LAST: AtomicU32 = AtomicU32::new(0);
        whisper_rs::install_logging_hooks();
        // whisper.cpp wants a file.
        let number = LAST.fetch_add(1, Ordering::Relaxed);
        let name = format!("rym-speech-{}-{number}.bin", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::write(&path, MODEL).context("cannot unpack the speech detector")?;
        let mut params = WhisperVadContextParams::default();
        // The model is so small that more threads mostly wait for each other.
        params.set_n_threads(1);
        let context = WhisperVadContext::new(&path.to_string_lossy(), params);
        let removed = fs::remove_file(&path);
        let context = context.context("cannot load the speech detector")?;
        removed.context("cannot remove the unpacked speech detector")?;
        Ok(Self(context))
    }

    /// Whether somebody clearly speaks in these mono samples at
    /// [`Clip::RATE`](crate::audio::Clip::RATE). It can miss a voice far from the microphone. A minute
    /// takes about 0.1 s.
    pub fn hears_speech(&mut self, samples: &[f32]) -> Result<bool> {
        let heard = self.0.detect_speech(samples);
        heard.context("the speech detector failed")?;
        let likely = self.0.probabilities().iter().filter(|&&p| p > LIKELY);
        Ok(likely.count() >= LEAST)
    }
}
