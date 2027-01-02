//! Applies the mode of a take, and keeps what the user said in case the result is not right.

pub mod cleanup;
mod prompt;

pub use prompt::Prompt;

use std::path::PathBuf;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use anyhow::{Result, bail};
use rym::context::{Access, Place};
use rym::engine::Event;
use rym::format::{Provider, Request};
use rym::mode::{CustomMode, Mode, ModelChoice, Service};
use rym::paste;
use rym::transcribe::Language;
use tauri::AppHandle;

use crate::{cloud, language_model};

/// What applies this mode: only what the user chose for it, so nothing ever stands in for a model on
/// this Mac that fails. The transcript is in this language.
pub fn provider(app: &AppHandle, mode: &Mode, language: Language) -> Option<Provider> {
    match mode {
        Mode::Plain => None,
        Mode::Clean(clean) => Some(tidy(language, || {
            on_this_mac(|| language_model::cleaner(app, *clean))
        })),
        Mode::Custom(mode) => choose(
            mode,
            |mode| on_this_mac(|| language_model::provider(app, mode)),
            |service, mode| cloud::provider(app, service, mode),
        ),
    }
}

/// The model on this Mac, or what stands in for it in the tests.
fn on_this_mac(model: impl FnOnce() -> Provider) -> Provider {
    match format_file() {
        Some(file) => Provider::new(Place::Local, move |request| wait_for(file, request)),
        None => model(),
    }
}

/// What applies the mode Clean. S1-mini makes wrong English of any other language.
fn tidy(language: Language, model: impl FnOnce() -> Provider) -> Provider {
    if language != Language::English {
        return Provider::new(Place::Local, |_| {
            bail!("Clean is only for English. Use another mode, or a speech model for English.")
        });
    }
    Provider {
        may_be_empty: true,
        ..model()
    }
}

/// The tests have providers of their own.
pub fn choose(
    mode: &CustomMode,
    local: impl FnOnce(CustomMode) -> Provider,
    cloud: impl FnOnce(Service, CustomMode) -> Provider,
) -> Option<Provider> {
    match mode.model {
        ModelChoice::Off => None,
        ModelChoice::Local => Some(local(mode.clone())),
        ModelChoice::Cloud(service) => Some(cloud(service, mode.clone())),
    }
}

/// Where [`provider`] processes the text of the mode.
fn place(mode: &CustomMode) -> Option<Place> {
    match mode.model {
        ModelChoice::Off => None,
        ModelChoice::Local => Some(Place::Local),
        ModelChoice::Cloud(service) => Some(Place::Remote(service)),
    }
}

/// The mode for a take that starts now. It leaves out every source that its provider may not use, so
/// that RYM does not read it for nothing. Without a provider, those are all of them.
pub fn mode(mut mode: Mode) -> Mode {
    if let Mode::Custom(mode) = &mut mode {
        let place = place(mode);
        mode.context = mode.context.map(|_, access| match place {
            Some(place) if access.allows(place) => access,
            _ => Access::Off,
        });
    }
    mode
}

fn format_file() -> Option<PathBuf> {
    std::env::var_os("RYM_FORMAT_FILE").map(PathBuf::from)
}

/// Stands in for the language model on this Mac in the tests: its answer is the file, once there is one, with the
/// context in place of `{context}`.
fn wait_for(file: PathBuf, request: &Request) -> Result<String> {
    while !request.is_cancelled() {
        if let Ok(text) = std::fs::read_to_string(&file) {
            return Ok(text.replace("{context}", &request.context.quoted()));
        }
        thread::sleep(Duration::from_millis(20));
    }
    bail!("RYM_FORMAT_FILE did not appear.")
}

/// The last transcript as RYM heard it, before the vocabulary and any formatting. Only in memory,
/// whether or not the history is on.
#[derive(Default)]
pub struct LastTranscript(Mutex<Option<String>>);

impl LastTranscript {
    pub fn on(&self, event: &Event) {
        if let Event::Transcribed { heard, .. } = event {
            *self.0.lock().unwrap() = Some(heard.clone());
        }
    }

    pub fn exists(&self) -> bool {
        self.0.lock().unwrap().is_some()
    }

    pub fn copy(&self) {
        if let Some(text) = &*self.0.lock().unwrap()
            && let Err(error) = paste::copy(text)
        {
            eprintln!("{error:#}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use rym::audio::Clip;
    use rym::context::Sources;
    use rym::engine::{Engine, Stage};
    use rym::format::Formatter;
    use rym::mode::Clean;
    use rym::paste::Delivery;

    use super::*;

    #[test]
    fn a_mode_reads_only_what_its_model_may_use() {
        let mut custom = CustomMode {
            id: "1".into(),
            name: "Edit".into(),
            prompt: "Do what I say.".into(),
            examples: Vec::new(),
            context: Sources {
                selected_text: Access::Local,
                clipboard: Access::Remote,
            },
            model: ModelChoice::Off,
        };
        let taken = |custom: &CustomMode| match mode(Mode::Custom(custom.clone())) {
            Mode::Custom(taken) => taken,
            other => panic!("{other:?} took its place"),
        };
        assert_eq!(taken(&custom).context, Sources::default());
        assert_eq!(taken(&custom).prompt, custom.prompt);
        custom.model = ModelChoice::Local;
        assert_eq!(taken(&custom), custom);
    }

    /// How a take in the mode Clean ends, and what was pasted.
    fn clean(language: Language, answer: &'static str) -> (Event, Vec<String>) {
        let formatter = Formatter {
            mode: Box::new(|| Mode::Clean(Clean::default())),
            provider: Box::new(move |_| {
                let model = move || Provider::new(Place::Local, move |_| Ok(answer.into()));
                Some(tidy(language, model))
            }),
            ..Default::default()
        };
        let clip = Clip::from_interleaved(&[0.0], 1, Clip::RATE).unwrap();
        let (paste, pasted) = channel();
        let aim = move || {
            let paste = paste.clone();
            move |text: &str| {
                paste.send(text.to_owned())?;
                Ok(Delivery::Confirmed)
            }
        };
        let said = |_: &Clip| Ok("um".to_owned());
        let (engine, events) = Engine::with_formatter(Box::new(clip), formatter, said, aim);
        engine.start();
        engine.stop();
        let is_end = |event: &Event| {
            matches!(
                event,
                Event::NoSpeech { .. } | Event::Delivered { .. } | Event::Failed { .. }
            )
        };
        let end = events.iter().find(is_end).unwrap();
        drop((engine, events));
        (end, pasted.iter().collect())
    }

    #[test]
    fn clean_runs_only_for_english_and_may_leave_out_everything() {
        let (end, pasted) = clean(Language::English, "Text.");
        assert!(matches!(end, Event::Delivered { .. }), "{end:?}");
        assert_eq!(pasted, ["Text."]);

        let (end, pasted) = clean(Language::English, "\n");
        assert!(matches!(end, Event::NoSpeech { .. }), "{end:?}");
        assert!(pasted.is_empty());

        let (end, pasted) = clean(Language::Chinese, "Wrong.");
        let Event::Failed { stage, error, .. } = end else {
            panic!("{end:?}");
        };
        assert_eq!(stage, Stage::Formatting);
        assert!(error.to_string().contains("only for English"));
        assert!(pasted.is_empty());
    }
}
