//! Applies the mode of a take, and keeps what the user said in case the result is not right.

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
use rym::mode::{CustomMode, Mode, ModelChoice};
use rym::paste;
use tauri::AppHandle;

use crate::{cloud, language_model};

/// What applies this mode: only what the user chose for it, so nothing ever stands in for a model on
/// this Mac that fails.
pub fn provider(app: &AppHandle, mode: &Mode) -> Option<Provider> {
    match mode {
        Mode::Plain => None,
        Mode::Custom(mode) => choose(
            mode,
            |mode| on_this_mac(|| language_model::provider(app, mode)),
            |mode| cloud::provider(app, mode),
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

/// The tests have providers of their own.
pub fn choose(
    mode: &CustomMode,
    local: impl FnOnce(CustomMode) -> Provider,
    cloud: impl FnOnce(CustomMode) -> Provider,
) -> Option<Provider> {
    match mode.model {
        ModelChoice::Off => None,
        ModelChoice::Local => Some(local(mode.clone())),
        ModelChoice::Cloud => Some(cloud(mode.clone())),
    }
}

/// Where [`provider`] processes the text of the mode.
fn place(mode: &CustomMode) -> Option<Place> {
    match mode.model {
        ModelChoice::Off => None,
        ModelChoice::Local => Some(Place::Local),
        ModelChoice::Cloud => Some(Place::Remote),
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
    use rym::context::Sources;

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
            Mode::Plain => panic!("the mode is gone"),
        };
        assert_eq!(taken(&custom).context, Sources::default());
        assert_eq!(taken(&custom).prompt, custom.prompt);
        custom.model = ModelChoice::Local;
        assert_eq!(taken(&custom), custom);
    }
}
