use std::fs::File;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

use crate::audio::Clip;
use crate::model_file;

const DEFAULT_MODEL: &str = "ggml-large-v3-turbo-q5_0.bin";

const MIN_SAMPLES: usize = Clip::RATE as usize * 11 / 10;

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

pub struct Transcriber(WhisperState);

impl Transcriber {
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
        let state = WhisperContext::new_with_params(model, params)
            .and_then(|context| context.create_state())
            .with_context(|| failed(model))?;
        let mut transcriber = Self(state);
        transcriber.infer(&[])?;
        Ok(transcriber)
    }

    /// Returns an empty string when the clip holds no speech.
    pub fn transcribe(&mut self, clip: &Clip) -> Result<String> {
        if !has_speech(clip) {
            return Ok(String::new());
        }
        let text = self.infer(clip.samples())?;
        if text.contains(char::is_alphanumeric) {
            Ok(text)
        } else {
            Ok(String::new())
        }
    }

    fn infer(&mut self, samples: &[f32]) -> Result<String> {
        let mut samples = samples.to_vec();
        samples.resize(samples.len().max(MIN_SAMPLES), 0.0);

        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_language(Some("en"));
        params.set_no_context(true);
        params.set_suppress_nst(true);
        params.set_print_progress(false);
        self.0.full(params, &samples)?;

        let mut text = String::new();
        for segment in self.0.as_iter() {
            text.push_str(&segment.to_str_lossy()?);
        }
        Ok(text.trim().to_owned())
    }
}

/// Whisper invents "Thank you." for silence, and its no-speech score does not catch it on every
/// model. Speech rises well above its own background for longer than a click or a thump does.
fn has_speech(clip: &Clip) -> bool {
    const FRAME: usize = Clip::RATE as usize * 30 / 1000;
    const RISE: f32 = 10.0; // power ratio, 10 dB
    const MIN_LOUD_FRAMES: usize = 6;

    let mut power: Vec<f32> = clip
        .samples()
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
