//! Turns speech into text with any speech model: one of whisper.cpp in the app itself, or another one in
//! a helper process `rym-speech-model`, see `src/bin`.

mod helper;
mod protocol;

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use rym::audio::Clip;
use rym::gguf;
use rym::live::Segment;
use rym::transcribe::{self, Language, Reading, Transcriber, has_speech, parts};

use helper::Helper;

/// The kinds of GGUF models that RYM was tested with: Parakeet, and Cohere Transcribe 1 and 2.
const KINDS: [&str; 3] = ["parakeet", "cohere_asr", "cohere_v2"];

/// Cohere Transcribe 1 loses a third of the words in a clip of 60 s, without an error. In parts of up to
/// 30 s, no model lost any.
const LONGEST: usize = 25 * Clip::RATE as usize;

pub enum Speech {
    Whisper(Transcriber),
    Helper(Helper),
}

/// Fails if the file cannot be a speech model. Takes milliseconds, unlike [`Speech::load`].
pub fn check(path: &Path) -> Result<()> {
    if is_gguf(path) {
        check_gguf(path).with_context(|| failed(path))
    } else {
        transcribe::check(path)
    }
}

fn is_gguf(path: &Path) -> bool {
    let mut magic = [0; gguf::MAGIC.len()];
    let read = File::open(path).and_then(|mut file| file.read_exact(&mut magic));
    read.is_ok() && magic == *gguf::MAGIC
}

fn check_gguf(path: &Path) -> Result<()> {
    let file = File::open(path)?;
    let size = file.metadata()?.len();
    let kind =
        gguf::check(file, size).context("the file is incomplete, damaged or not supported")?;
    ensure!(
        KINDS.contains(&kind.as_str()),
        "RYM does not transcribe with models of the kind “{kind}”"
    );
    Ok(())
}

fn failed(path: &Path) -> String {
    format!("cannot load model {}", path.display())
}

/// The same as those of [`Transcriber`], for any model.
impl Speech {
    /// `helper` is the program that runs a model of another kind than Whisper. Those are for English here,
    /// whatever the `language` is.
    pub fn load(helper: &Path, path: &Path, language: Language) -> Result<Self> {
        if !is_gguf(path) {
            return Ok(Self::Whisper(
                Transcriber::load(path)?.with_language(language),
            ));
        }
        check(path)?;
        let helper = Helper::load(helper, path).with_context(|| failed(path))?;
        Ok(Self::Helper(helper))
    }

    pub fn language(&self) -> Language {
        match self {
            Self::Whisper(transcriber) => transcriber.language(),
            Self::Helper(_) => Language::English,
        }
    }

    pub fn transcribe(&mut self, clip: &Clip) -> Result<String> {
        let helper = match self {
            Self::Whisper(transcriber) => return transcriber.transcribe(clip),
            Self::Helper(helper) => helper,
        };
        let mut text = Vec::new();
        for part in parts(clip.samples(), LONGEST) {
            // Both models of Cohere invent words for silence too.
            if has_speech(part) {
                let segments = helper.read(part, false, &|| false)?;
                text.extend(segments.into_iter().map(|segment| segment.text));
            }
        }
        Ok(text.join(" "))
    }

    pub fn prepare_live(&mut self, stop: &dyn Fn() -> bool) -> Result<Duration> {
        let helper = match self {
            Self::Whisper(transcriber) => return transcriber.prepare_live(stop),
            Self::Helper(helper) => helper,
        };
        let mut fastest = Duration::MAX;
        for _ in 0..4 {
            let started = Instant::now();
            helper.read(&[], true, stop)?;
            fastest = fastest.min(started.elapsed());
        }
        Ok(fastest)
    }

    pub fn release_live(&mut self) {
        if let Self::Whisper(transcriber) = self {
            transcriber.release_live();
        }
    }

    /// A segment is a sentence. If the model does not know when a word was said, there is one segment for
    /// the whole window.
    pub fn read(
        &mut self,
        samples: &[f32],
        reading: Reading,
        stop: &dyn Fn() -> bool,
    ) -> Result<Vec<Segment>> {
        let helper = match self {
            Self::Whisper(transcriber) => return transcriber.read(samples, reading, stop),
            Self::Helper(helper) => helper,
        };
        ensure!(!stop(), "stopped");
        if reading != Reading::Everything && !has_speech(samples) {
            return Ok(Vec::new());
        }
        Ok(helper.read(samples, true, stop)?)
    }
}
