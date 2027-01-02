//! Writes what a meeting recorded into the folder in `RYM_MEETING_DIR`, for the tests.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use anyhow::{Context, Result};
use rym::meeting::{Event, Track};
use serde_json::json;

/// One line of JSON for each event, and the samples of each track one after the other.
pub struct Dump {
    events: BufWriter<File>,
    microphone: BufWriter<File>,
    system: BufWriter<File>,
}

impl Dump {
    /// `None` unless a test asks for it.
    pub fn new() -> Result<Option<Self>> {
        let Some(dir) = std::env::var_os("RYM_MEETING_DIR").map(PathBuf::from) else {
            return Ok(None);
        };
        fs::create_dir_all(&dir)?;
        let create = |name: &str| {
            let file = File::create(dir.join(name));
            file.map(BufWriter::new)
                .with_context(|| format!("cannot create {name}"))
        };
        Ok(Some(Self {
            events: create("events.jsonl")?,
            microphone: create("microphone.f32")?,
            system: create("system.f32")?,
        }))
    }

    pub fn write(&mut self, event: &Event) -> Result<()> {
        let line = match event {
            Event::On { track, at, input } => {
                json!({"kind": "on", "track": name(track), "at": at.0, "input": input})
            }
            Event::Audio(buffer) => {
                let file = match buffer.track {
                    Track::Microphone => &mut self.microphone,
                    Track::System => &mut self.system,
                };
                for sample in &buffer.samples {
                    file.write_all(&sample.to_le_bytes())?;
                }
                file.flush()?;
                let count = buffer.samples.len();
                json!({"kind": "audio", "track": name(&buffer.track), "at": buffer.at.0, "count": count})
            }
            Event::Dropped { track, from, to } => {
                json!({"kind": "dropped", "track": name(track), "at": from.0, "to": to.0})
            }
            Event::Silent { track, since } => {
                json!({"kind": "silent", "track": name(track), "at": since.0})
            }
            Event::Heard { track, at } => {
                json!({"kind": "heard", "track": name(track), "at": at.0})
            }
            Event::Off { track, at, why } => {
                json!({"kind": "off", "track": name(track), "at": at.0, "why": format!("{why:?}")})
            }
        };
        writeln!(self.events, "{line}")?;
        Ok(self.events.flush()?)
    }
}

fn name(track: &Track) -> &'static str {
    match track {
        Track::Microphone => "microphone",
        Track::System => "system",
    }
}
