//! Applies the mode of a take, and keeps what the user said in case the result is not right.
//!
//! docs/formatting.md has the decisions.

use std::path::PathBuf;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use anyhow::{Result, bail};
use rym::engine::Event;
use rym::format::{Provider, Request};
use rym::mode::CustomMode;
use rym::paste;

/// What applies this mode. RYM has no language model yet, so nothing does.
pub fn provider(_: &CustomMode) -> Option<Provider> {
    let file = PathBuf::from(std::env::var_os("RYM_FORMAT_FILE")?);
    Some(Provider::new(move |request| wait_for(file, request)))
}

/// Stands in for a language model in the tests: its answer is the file, once there is one.
fn wait_for(file: PathBuf, request: &Request) -> Result<String> {
    while !request.is_cancelled() {
        if let Ok(text) = std::fs::read_to_string(&file) {
            return Ok(text);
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
