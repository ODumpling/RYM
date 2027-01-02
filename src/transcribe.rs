use std::ffi::c_void;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

use crate::audio::Clip;
use crate::live::Segment;
use crate::model_file;

const DEFAULT_MODEL: &str = "ggml-large-v3-turbo-q5_0.bin";

const MIN_SAMPLES: usize = Clip::RATE as usize * 11 / 10;

/// The Chinese model loses, repeats or invents sentences in a clip of more than 30 s, because it rarely
/// writes the timestamps that whisper.cpp needs to go on after that. Fast speech loses them earlier.
const LONGEST_CHINESE: usize = Clip::RATE as usize * 15;

/// Some models invent words for noise, but doubt then that anybody speaks. In our tests, the
/// doubt was at least 0.44 for noise, and at most 0.13 for soft, noisy and compressed speech.
const NO_SPEECH: f32 = 0.4;

pub fn default_model() -> Result<PathBuf> {
    Ok(crate::data_dir()?.join("models").join(DEFAULT_MODEL))
}

/// Fails if the file cannot be a whisper.cpp model. Takes milliseconds, unlike `Transcriber::load`.
pub fn check(model: &Path) -> Result<()> {
    File::open(model)
        .map_err(Into::into)
        .and_then(model_file::check)
        .with_context(|| failed(model))
}

fn failed(model: &Path) -> String {
    format!("cannot load model {}", model.display())
}

/// What somebody speaks. Whisper writes its text in the same language.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    Chinese,
}

impl Language {
    /// As Whisper names it.
    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Chinese => "zh",
        }
    }

    /// More than fast speech has. Whisper often needs two tokens for a Chinese character, and fast
    /// speech from `say` had up to 15 in a second.
    fn tokens_per_second(self) -> i32 {
        match self {
            Self::English => 7,
            Self::Chinese => 16,
        }
    }
}

pub struct Transcriber {
    language: Language,
    context: WhisperContext,
    state: WhisperState,
    /// Made for the first live text. With flash attention, whisper.cpp also reads what an earlier pass
    /// of another length left in the state, so one state for both changes the text of a complete clip.
    live: Option<WhisperState>,
}

/// What the text of a window is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    /// It is replaced in a moment, so it must be fast. It can have a sentence twice.
    Provisional,
    Stable,
    /// Also the words that the model itself doubts, for a caller who finds out whether anybody speaks.
    Everything,
}

impl Transcriber {
    /// For English. See [`with_language`](Self::with_language).
    pub fn load(model: &Path) -> Result<Self> {
        if !model.is_file() {
            let name = model.file_name().unwrap_or_default().to_string_lossy();
            bail!(
                "no model at {path}\ndownload it with:\n  curl -L --fail --create-dirs -o '{path}' \
                 https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{name}",
                path = model.display(),
            );
        }
        check(model)?;
        whisper_rs::install_logging_hooks();
        let mut params = WhisperContextParameters::default();
        params.flash_attn(true);
        let context =
            WhisperContext::new_with_params(model, params).with_context(|| failed(model))?;
        let state = context.create_state().with_context(|| failed(model))?;
        let mut transcriber = Self {
            language: Language::default(),
            context,
            state,
            live: None,
        };
        transcriber.infer(&[])?;
        Ok(transcriber)
    }

    pub fn with_language(self, language: Language) -> Self {
        Self { language, ..self }
    }

    /// What it writes.
    pub fn language(&self) -> Language {
        self.language
    }

    /// Returns an empty string when the clip holds no speech.
    pub fn transcribe(&mut self, clip: &Clip) -> Result<String> {
        if !has_speech(clip.samples()) {
            return Ok(String::new());
        }
        let samples = clip.samples();
        let text = match self.language {
            Language::Chinese => self.infer_in_parts(samples)?,
            Language::English => self.infer(samples)?,
        };
        if text.contains(char::is_alphanumeric) {
            Ok(text)
        } else {
            Ok(String::new())
        }
    }

    /// Makes the next `read` as fast as the others. Returns how long the shortest reading takes. `stop`
    /// is as for `read`.
    pub fn prepare_live(&mut self, stop: &dyn Fn() -> bool) -> Result<Duration> {
        // The first one can include the start of the hardware, and other work can slow down any.
        let mut fastest = Duration::MAX;
        for _ in 0..4 {
            let started = Instant::now();
            self.read(&[], Reading::Provisional, stop)?;
            fastest = fastest.min(started.elapsed());
        }
        Ok(fastest)
    }

    /// Frees the memory that only `read` needs, until it is called again.
    pub fn release_live(&mut self) {
        self.live = None;
    }

    /// Reads one window of a [`Live`](crate::live::Live), at most 20 s. It is faster than
    /// [`transcribe`](Self::transcribe), because it looks only at the window and not at 30 s.
    ///
    /// Fails soon after `stop` returns true, but not in the middle of a pass of the encoder.
    pub fn read(
        &mut self,
        samples: &[f32],
        reading: Reading,
        stop: &dyn Fn() -> bool,
    ) -> Result<Vec<Segment>> {
        ensure!(!stop(), "stopped");
        let samples = padded(samples);
        let seconds = samples.len() as i32 / Clip::RATE as i32 + 1;
        let mut params = params(self.language);
        // The encoder has 50 positions for a second. In steps of 256, whisper.cpp needs no padding,
        // which would hold what an earlier pass left there.
        let must_be_sure = reading != Reading::Provisional && self.repeats_itself();
        let spare = if must_be_sure { 640 } else { 128 };
        let positions = (seconds * 50 + spare).max(512) as u32;
        let positions = positions.next_multiple_of(256) as i32;
        // All of them are not such a step. The state for complete clips never has another number.
        let all = must_be_sure && positions > self.context.n_audio_ctx();
        if !all {
            params.set_audio_ctx(positions);
        }
        // Nobody speaks that fast, so this ends a repetition.
        params.set_max_tokens(12 + seconds * self.language.tokens_per_second());
        if reading == Reading::Provisional {
            // No second try at a doubtful text.
            params.set_temperature_inc(0.0);
        }
        if reading == Reading::Everything {
            // Else whisper.cpp leaves out what it doubts.
            params.set_no_speech_thold(1.0);
        }
        // `set_abort_callback_safe` of whisper-rs 0.16 calls the closure through a wrong pointer.
        unsafe extern "C" fn stopped(stop: *mut c_void) -> bool {
            unsafe { (*stop.cast::<&dyn Fn() -> bool>())() }
        }
        // Both live longer than the call that uses them.
        unsafe {
            params.set_abort_callback(Some(stopped));
            params.set_abort_callback_user_data((&raw const stop).cast_mut().cast());
        }
        let state = if all {
            &mut self.state
        } else {
            if self.live.is_none() {
                self.live = Some(self.context.create_state()?);
            }
            self.live.as_mut().context("made above")?
        };
        let read = state.full(params, &samples);
        ensure!(!stop(), "stopped");
        read?;

        let time = |centiseconds: i64| Duration::from_millis(centiseconds.max(0) as u64 * 10);
        let mut segments = Vec::new();
        for segment in state.as_iter() {
            let text = segment.to_str_lossy()?.trim().to_owned();
            let speech =
                reading == Reading::Everything || segment.no_speech_probability() < NO_SPEECH;
            if speech && text.contains(char::is_alphanumeric) {
                segments.push(Segment {
                    start: time(segment.start_timestamp()),
                    end: time(segment.end_timestamp()),
                    text,
                });
            }
        }
        Ok(segments)
    }

    /// A model with a decoder that was cut down, such as the default one, writes a sentence twice if the
    /// encoder has too little to look at. Others do not, and can lose words with all of it.
    fn repeats_itself(&self) -> bool {
        self.context.model_n_text_layer() < self.context.model_n_audio_layer()
    }

    /// The text has no spaces between the parts, as in Chinese.
    fn infer_in_parts(&mut self, samples: &[f32]) -> Result<String> {
        let mut text = String::new();
        let parts = parts(samples, LONGEST_CHINESE);
        for part in parts.into_iter().filter(|part| has_speech(part)) {
            text.push_str(&self.infer(part)?);
        }
        Ok(text)
    }

    fn infer(&mut self, samples: &[f32]) -> Result<String> {
        self.state.full(params(self.language), &padded(samples))?;

        let mut text = String::new();
        for segment in self.state.as_iter() {
            text.push_str(&segment.to_str_lossy()?);
        }
        Ok(text.trim().to_owned())
    }
}

fn params(language: Language) -> FullParams<'static, 'static> {
    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    params.set_language(Some(language.code()));
    params.set_no_context(true);
    params.set_suppress_nst(true);
    params.set_print_progress(false);
    params
}

fn padded(samples: &[f32]) -> Vec<f32> {
    let mut samples = samples.to_vec();
    samples.resize(samples.len().max(MIN_SAMPLES), 0.0);
    samples
}

/// Cuts a clip that is longer than `longest` into parts of about the same length, each time where it is
/// quietest. None is longer than that, and none is short, because a model invents words for a noise that
/// has no speech next to it.
pub fn parts(samples: &[f32], longest: usize) -> Vec<&[f32]> {
    const STEP: usize = Clip::RATE as usize / 100;
    const PAUSE: usize = 20 * STEP;
    /// How far a cut can be from the even one.
    const REACH: usize = Clip::RATE as usize * 3 / 2;

    if samples.len() <= longest {
        return vec![samples];
    }
    let count = samples.len().div_ceil(longest - 2 * REACH);
    let mut parts = Vec::new();
    let mut start = 0;
    for number in 1..count {
        let even = samples.len() * number / count;
        let power = |at: &usize| samples[*at..at + PAUSE].iter().map(|s| s * s).sum::<f32>();
        let pauses = (even - REACH..even + REACH - PAUSE).step_by(STEP);
        let quietest = pauses.min_by(|a, b| power(a).total_cmp(&power(b)));
        let end = quietest.map_or(even, |at| at + PAUSE / 2);
        parts.push(&samples[start..end]);
        start = end;
    }
    parts.push(&samples[start..]);
    parts
}

/// Whether there can be words. Whisper invents "Thank you." for silence, and its no-speech score does not
/// catch it on every model. Speech rises well above its own background for longer than a click or a thump does.
pub fn has_speech(samples: &[f32]) -> bool {
    const FRAME: usize = Clip::RATE as usize * 30 / 1000;
    const RISE: f32 = 10.0; // power ratio, 10 dB
    const MIN_LOUD_FRAMES: usize = 6;

    let mut power: Vec<f32> = samples
        .chunks(FRAME)
        .map(|frame| frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32)
        .filter(|&power| power > 0.0)
        .collect();
    power.sort_by(f32::total_cmp);
    let Some(&background) = power.get(power.len() / 10) else {
        return false;
    };
    power.iter().filter(|&&p| p > background * RISE).count() >= MIN_LOUD_FRAMES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_long_clips_in_pauses_and_loses_nothing() {
        let second = Clip::RATE as usize;
        for seconds in [16, 24, 25, 60, 601] {
            let mut samples = vec![0.5; seconds * second + 7];
            // A pause of 0.3 s in each second.
            for pause in samples.chunks_mut(second) {
                let end = pause.len().min(second * 3 / 10);
                pause[..end].fill(0.0);
            }
            let parts = parts(&samples, LONGEST_CHINESE);
            assert_eq!(parts.concat(), samples);
            for part in &parts {
                assert!((4 * second..=LONGEST_CHINESE).contains(&part.len()));
            }
            assert!(parts[1..].iter().all(|part| part[0] == 0.0));
        }
    }
}
