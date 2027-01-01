//! The window where the user reads, searches, plays and exports saved meetings.
//!
//! The page never sees a file. It asks for the sound of some seconds at a time, by the number of a
//! meeting, and RYM writes what it copies or saves. `docs/meetings.md` has the reasons.

use std::fs;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use rym::archive::{MeetingId, SegmentId};
use rym::audio::Clip;
use rym::paste;
use rym::review::{self, Format, Style, Text};
use serde::Serialize;
use tauri::ipc::Response;
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::archive::{self, SavedMeetings};
use crate::show_window;

const WINDOW: &str = "meetings";

/// The most sound for one call, which is 2 MB.
const PART: f64 = 30.0;

/// Call it on the main thread.
pub fn show(app: &AppHandle) {
    show_window(app, WINDOW);
}

#[tauri::command]
pub fn show_meetings(app: AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || show(&handle));
}

/// What a search found in one meeting.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    meeting: MeetingId,
    segments: Vec<SegmentId>,
    first: Option<Quote>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Quote {
    /// In seconds.
    start: f64,
    speaker: Option<String>,
    text: String,
}

// These wait for the disk, so they do not run on the main thread.

#[tauri::command(async)]
pub fn search_meetings(
    meetings: State<SavedMeetings>,
    query: String,
) -> Result<Vec<Found>, String> {
    let found = meetings.search(&query);
    let found = found.map_err(|error| format!("RYM could not search the meetings: {error:#}."))?;
    let found = found.into_iter().map(|found| Found {
        meeting: found.meeting,
        segments: found.segments,
        first: found.first.map(|quote| Quote {
            start: quote.segment.start.as_secs_f64(),
            speaker: quote.speaker,
            text: quote.segment.text,
        }),
    });
    Ok(found.collect())
}

/// An empty title gives the default one back.
#[tauri::command(async)]
pub fn rename_meeting(app: AppHandle, id: MeetingId, title: String) -> Result<(), String> {
    let meetings = app.state::<SavedMeetings>();
    let renamed = meetings.correct(|| review::rename(&meetings.open(id)?, &title));
    archive::publish(&app);
    renamed.map_err(|error| format!("RYM could not save the title: {error:#}."))
}

/// The sound of both tracks from `start` on, for so many seconds: samples of 32 bits at 16 kHz.
#[tauri::command(async)]
pub fn meeting_audio(
    meetings: State<SavedMeetings>,
    id: MeetingId,
    start: f64,
    seconds: f64,
) -> Result<Response, String> {
    let play = || {
        let start = Duration::try_from_secs_f64(start).context("there is no such time")?;
        let samples = (seconds.clamp(0.0, PART) * f64::from(Clip::RATE)).round() as usize;
        review::sound(&meetings.open(id)?, start, samples)
    };
    let sound = play().map_err(|error| format!("RYM could not play the audio: {error:#}."))?;
    let bytes: Vec<u8> = sound.into_iter().flat_map(f32::to_le_bytes).collect();
    Ok(Response::new(bytes))
}

/// Copies the transcript, or only the part from one segment to another.
#[tauri::command(async)]
pub fn copy_meeting(
    meetings: State<SavedMeetings>,
    id: MeetingId,
    part: Option<(SegmentId, SegmentId)>,
    style: Style,
) -> Result<(), String> {
    let what = part.map_or(Text::Meeting, |(first, last)| Text::Part(first..=last));
    let copy = || paste::copy(&review::text(&meetings.open(id)?, &what, style)?);
    copy().map_err(|error| format!("RYM could not copy this: {error:#}."))
}

/// Saves the transcript where the user wants it. Returns false if they do not want it after all.
#[tauri::command]
pub async fn export_meeting(
    window: WebviewWindow,
    id: MeetingId,
    style: Style,
) -> Result<bool, String> {
    // The dialog waits for the user.
    let saved = tauri::async_runtime::spawn_blocking(move || export(&window, id, style)).await;
    let saved = saved.unwrap_or_else(|error| Err(anyhow!(error)));
    saved.map_err(|error| format!("RYM could not export the transcript: {error:#}."))
}

fn export(window: &WebviewWindow, id: MeetingId, style: Style) -> Result<bool> {
    let record = window.state::<SavedMeetings>().open(id)?;
    let text = review::text(&record, &Text::Meeting, style)?;
    save_as(window, &review::title(&record)?, style.format, &text)
}

/// Writes `text` to a new file where the user wants it. Returns false if they do not want it after all.
/// Waits for them, so do not call it on the main thread.
pub fn save_as(window: &WebviewWindow, name: &str, format: Format, text: &str) -> Result<bool> {
    let (kind, ending) = match format {
        Format::Plain => ("Plain Text", "txt"),
        Format::Markdown => ("Markdown", "md"),
    };
    let name = format!("{}.{ending}", file_name(name));
    let dialog = window.dialog().file().set_parent(window);
    let dialog = dialog.set_file_name(name).add_filter(kind, &[ending]);
    let Some(path) = dialog.blocking_save_file() else {
        return Ok(false);
    };
    fs::write(path.into_path()?, text).context("cannot write the file")?;
    Ok(true)
}

/// A title can have what a file name cannot.
fn file_name(title: &str) -> String {
    let name = title.replace(['/', ':', '\\'], "-");
    // With its ending, at most 255 bytes, which is the limit of macOS.
    let name: String = name.trim_start_matches('.').chars().take(60).collect();
    match name.trim() {
        "" => "Meeting".into(),
        name => name.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_becomes_a_name_for_a_file() {
        for (title, name) in [
            ("Thursday evening meeting", "Thursday evening meeting"),
            ("Q1/Q2: ../plans", "Q1-Q2- ..-plans"),
            ("..", "Meeting"),
            (".hidden", "hidden"),
        ] {
            assert_eq!(file_name(title), name);
        }
        assert_eq!(file_name(&"🎉".repeat(200)).len(), 240);
    }
}
