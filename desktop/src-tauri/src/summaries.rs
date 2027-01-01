//! Has the language model on this Mac write the summary of a saved meeting, and lets the user change it.
//!
//! RYM writes one only when the user asks for it. `docs/summaries.md` has the reasons.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow, ensure};
use rym::archive::{MeetingId, SegmentId};
use rym::review;
use rym::summary::kept::{self, By, CAUTION, Choice, Edit, Item, Kept, Kind, OUTDATED, Version};
use rym::summary::{Detail, Failure, Job, TEMPLATE, Transcript};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

use crate::archive::{self, SavedMeetings, Work};
use crate::language_model;
use crate::review::save_as;
use crate::store::Store;

/// The name of the settings file, and of the event with the [`MeetingId`] of a summary that changed.
const NAME: &str = "summary";

/// The most characters of the user's instructions. They are in each request to the model, twice.
const LIMIT: usize = 2000;

pub struct Summaries {
    store: Store,
    current: Mutex<Current>,
}

#[derive(Default)]
struct Current {
    settings: Settings,
    /// Why the last try failed.
    problems: BTreeMap<MeetingId, String>,
    /// The last one that did not come to its end. The next try goes on with it.
    unfinished: Option<(MeetingId, Job)>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    /// Empty for the ones of RYM.
    instructions: String,
}

/// The summary of one meeting.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    /// Whether there is a transcript to sum up.
    ready: bool,
    /// Why the last try failed.
    problem: Option<String>,
    /// What the user must know about every summary.
    caution: &'static str,
    current: Option<Shown>,
    /// A newer one that waits for the decision of the user.
    next: Option<Shown>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Shown {
    id: u64,
    edited: bool,
    /// What is wrong with all of it, in sentences.
    notices: Vec<String>,
    items: Vec<Claim>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Claim {
    id: u32,
    kind: Kind,
    text: String,
    owner: Option<String>,
    due: Option<String>,
    sources: Vec<SegmentId>,
    /// Why it can be wrong, in sentences.
    doubts: Vec<String>,
    by: By,
}

impl Summaries {
    pub fn load(store: &Store) -> Self {
        let settings = store.load(NAME);
        Self {
            store: store.clone(),
            current: Mutex::new(Current {
                settings,
                ..Current::default()
            }),
        }
    }

    fn current(&self) -> MutexGuard<'_, Current> {
        self.current.lock().unwrap()
    }

    /// Call it when a meeting is deleted, and nothing works on it any more.
    pub fn forget(&self, id: MeetingId) {
        let mut current = self.current();
        current.problems.remove(&id);
        current.unfinished.take_if(|(other, _)| *other == id);
    }
}

impl Settings {
    fn instructions(&self) -> &str {
        match self.instructions.as_str() {
            "" => TEMPLATE,
            instructions => instructions,
        }
    }
}

impl Shown {
    fn new(version: &Version, transcript: &Transcript) -> Self {
        let outdated = version.is_outdated(transcript).then(|| OUTDATED.into());
        Self {
            id: version.id,
            edited: version.is_edited(),
            notices: outdated.into_iter().chain(version.lacks()).collect(),
            items: version.shown().map(Claim::from).collect(),
        }
    }
}

impl From<&Item> for Claim {
    fn from(item: &Item) -> Self {
        let text = |detail: &Option<Detail>| detail.as_ref().map(|detail| detail.text.clone());
        Self {
            id: item.id,
            kind: item.kind,
            text: item.claim.text.clone(),
            owner: text(&item.owner),
            due: text(&item.due),
            sources: item.claim.sources.clone(),
            doubts: item.doubts(),
            by: item.by,
        }
    }
}

fn publish(app: &AppHandle, id: MeetingId) {
    let _ = app.emit(NAME, id);
}

/// Returns early if the work was ended, and keeps what it has for the next try.
fn write(app: &AppHandle, id: MeetingId, work: &Work) -> Result<()> {
    let record = app.state::<SavedMeetings>().open(id)?;
    if !kept::is_ready(&record)? {
        return Ok(());
    }
    // Before the minutes of work, because the new one could not be saved.
    Kept::of(&record)?;
    let transcript = kept::transcript(&record)?;
    let summaries = app.state::<Summaries>();
    let mut job = {
        let mut current = summaries.current();
        current.problems.remove(&id);
        let instructions = current.settings.instructions().to_owned();
        let unfinished = current.unfinished.take_if(|(other, _)| *other == id);
        let unfinished = unfinished.map(|(_, job)| job);
        unfinished
            .filter(|job| job.is_for(&transcript, &instructions))
            .unwrap_or_else(|| Job::new(transcript.clone(), &instructions))
    };
    let ended = || work.has_ended();
    let mut writer = language_model::summary_writer(app, &ended);
    let written = job.run(&mut writer, |share| {
        work.sums_up(share);
        archive::publish(app);
    });
    let save = |summary| {
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        app.state::<SavedMeetings>().correct(|| {
            // Cancel can come after the last word of the model.
            let is_wanted = !work.has_ended();
            if is_wanted {
                kept::add(&record, &transcript, summary, now as u64)?;
            }
            Ok(is_wanted)
        })
    };
    let problem = match written.map(save) {
        Ok(Ok(true)) => return Ok(()),
        Ok(Ok(false)) => None,
        Ok(Err(error)) => Some(error),
        Err(Failure::Cancelled) => None,
        Err(Failure::Endless) => Some(anyhow!("The language model did not come to an end.")),
        Err(Failure::Other(error)) => Some(error),
    };
    summaries.current().unfinished = Some((id, job));
    problem.map_or(Ok(()), Err)
}

// These wait for the disk, so they do not run on the main thread.

#[tauri::command(async)]
pub fn summary(app: AppHandle, id: MeetingId) -> Result<View, String> {
    let read = || {
        let record = app.state::<SavedMeetings>().open(id)?;
        let kept = Kept::of(&record)?;
        let transcript = kept::transcript(&record)?;
        let shown = |version: &Version| Shown::new(version, &transcript);
        anyhow::Ok(View {
            ready: kept::is_ready(&record)?,
            problem: app
                .state::<Summaries>()
                .current()
                .problems
                .get(&id)
                .cloned(),
            caution: CAUTION,
            current: kept.current.as_ref().map(shown),
            next: kept.next.as_ref().map(shown),
        })
    };
    read().map_err(|error| format!("RYM could not read the summary: {error:#}."))
}

/// Goes on where the last try of this meeting was cancelled or failed, if the transcript and the
/// instructions are the same.
#[tauri::command]
pub fn write_summary(app: AppHandle, id: MeetingId) {
    archive::start(&app, id, move |app, work| {
        work.sums_up(0.0);
        archive::publish(app);
        if let Err(error) = write(app, id, work)
            && !work.has_ended()
        {
            let why = format!("{error:#}");
            let problem = format!(
                "RYM could not write the summary. {}.",
                why.trim_end_matches('.')
            );
            eprintln!("{problem}");
            app.state::<Summaries>()
                .current()
                .problems
                .insert(id, problem);
        }
        publish(app, id);
    });
}

#[tauri::command]
pub fn cancel_summary(meetings: State<SavedMeetings>, id: MeetingId) {
    meetings.cancel_summary(id);
}

/// Changes the summary that the window shows, which is `version`.
#[tauri::command(async)]
pub fn edit_summary(app: AppHandle, id: MeetingId, version: u64, edit: Edit) -> Result<(), String> {
    let meetings = app.state::<SavedMeetings>();
    let edited = meetings.correct(|| kept::edit(&meetings.open(id)?, version, edit));
    publish(&app, id);
    edited.map_err(|error| format!("RYM could not save this: {error:#}."))
}

/// What becomes of `version`, which is newer than the one that the user has.
#[tauri::command(async)]
pub fn choose_summary(
    app: AppHandle,
    id: MeetingId,
    version: u64,
    choice: Choice,
) -> Result<(), String> {
    let meetings = app.state::<SavedMeetings>();
    let chosen = meetings.correct(|| kept::choose(&meetings.open(id)?, version, choice));
    publish(&app, id);
    chosen.map_err(|error| format!("RYM could not save this: {error:#}."))
}

/// Saves the summary where the user wants it. Returns false if they do not want it after all.
#[tauri::command]
pub async fn export_summary(window: WebviewWindow, id: MeetingId) -> Result<bool, String> {
    // The dialog waits for the user.
    let export = move || {
        let record = window.state::<SavedMeetings>().open(id)?;
        let text = kept::markdown(&record)?;
        let name = format!("{} summary", review::title(&record)?);
        save_as(&window, &name, review::Format::Markdown, &text)
    };
    let saved = tauri::async_runtime::spawn_blocking(export).await;
    let saved = saved.unwrap_or_else(|error| Err(anyhow!(error)));
    saved.map_err(|error| format!("RYM could not export the summary: {error:#}."))
}

/// What the model is told to write about, for every meeting.
#[derive(Serialize)]
pub struct Instructions {
    text: String,
    /// They are the ones of RYM.
    original: bool,
}

#[tauri::command(async)]
pub fn summary_instructions(summaries: State<Summaries>) -> Instructions {
    let current = summaries.current();
    Instructions {
        text: current.settings.instructions().into(),
        original: current.settings.instructions.is_empty(),
    }
}

/// Without any, the ones of RYM are back.
#[tauri::command(async)]
pub fn save_summary_instructions(
    summaries: State<Summaries>,
    text: String,
) -> Result<Instructions, String> {
    let text = text.trim();
    let save = || {
        ensure!(
            text.chars().count() <= LIMIT,
            "they have more than {LIMIT} characters"
        );
        let instructions = if text == TEMPLATE { "" } else { text };
        let settings = Settings {
            instructions: instructions.into(),
        };
        let mut current = summaries.current();
        summaries.store.save(NAME, &settings)?;
        current.settings = settings;
        Ok(())
    };
    save().map_err(|error| format!("RYM could not save the instructions: {error:#}."))?;
    Ok(summary_instructions(summaries))
}
