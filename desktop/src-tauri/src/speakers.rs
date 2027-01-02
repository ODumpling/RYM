//! Finds the speakers of saved meetings, and lets the user correct them.
//!
//! Without a speaker model there are no labels, and RYM never downloads one by itself.

use std::thread;
use std::time::Duration;

use anyhow::Result;
use rym::archive::{Gap, MeetingId, Record, SegmentId};
use rym::review::{self, Reason};
use rym::speakers::{self, Edit, Found, Person, Place, SpeakerId};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::archive::SavedMeetings;
use crate::dictation::Dictation;
use crate::speaker_model;

/// The name of the event with the [`MeetingId`] of a transcript or its speakers that changed.
const NAME: &str = "speakers";

/// The transcript of one meeting with its speakers.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    people: Vec<Speaker>,
    /// In the order of their start.
    segments: Vec<Segment>,
    /// What the transcript lacks, in the order of its start.
    notes: Vec<Note>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Note {
    /// In seconds.
    start: f64,
    end: f64,
    text: String,
    /// Neither track has sound, so there is nothing to play.
    paused: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Speaker {
    id: SpeakerId,
    /// The name, or "Speaker 1".
    title: String,
    name: Option<String>,
    place: Option<Place>,
    /// Who else is this person, each with the title of their own.
    merged: Vec<(SpeakerId, String)>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Segment {
    id: SegmentId,
    /// In seconds.
    start: f64,
    end: f64,
    place: Place,
    text: String,
    unclear: bool,
    speaker: Option<SpeakerId>,
    sure: bool,
    others: Vec<SpeakerId>,
    echo: bool,
    by_user: bool,
}

impl From<Person> for Speaker {
    fn from(person: Person) -> Self {
        let merged = person.merged.iter().map(|id| (*id, id.to_string()));
        Self {
            id: person.id,
            title: person.title(),
            merged: merged.collect(),
            name: person.name,
            place: person.place,
        }
    }
}

impl From<review::Note> for Note {
    fn from(note: review::Note) -> Self {
        Self {
            start: note.start.as_secs_f64(),
            end: note.end.as_secs_f64(),
            text: note.to_string(),
            paused: matches!(note.reason, Reason::Gap(_, Gap::Paused)),
        }
    }
}

/// How a try to find the speakers ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The user has not chosen a speaker model, so nobody wants to know.
    Off,
    Found,
    /// [`Found::problem`] has the reason.
    Failed,
    /// `ended` said so.
    Stopped,
}

/// Finds the speakers in the audio of a meeting and saves them with it. A dictation comes first, so
/// the thread has a low priority from then on. An
/// error means that not even the reason of a failure could be saved.
pub fn find(
    app: &AppHandle,
    record: &Record,
    ended: &dyn Fn() -> bool,
    heard: &mut dyn FnMut(Duration),
) -> Result<Outcome> {
    // The network hears 27 s at once, and a dictation can begin meanwhile. SAFETY: it takes no pointers.
    unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0) };
    let dictation = app.state::<Dictation>();
    let mut go_on = |time| {
        heard(time);
        while dictation.has_takes() && !ended() {
            thread::sleep(Duration::from_millis(50));
        }
        !ended()
    };
    let found =
        speaker_model::with_network(app, |network| speakers::find(record, network, &mut go_on));
    let meetings = app.state::<SavedMeetings>();
    let saved = match found {
        None => return Ok(Outcome::Off),
        Some(Ok(None)) => return Ok(Outcome::Stopped),
        Some(Ok(Some(analysis))) => meetings.correct(|| Found::save(record, analysis)),
        Some(Err(error)) => Err(error),
    };
    let Err(error) = saved else {
        return Ok(Outcome::Found);
    };
    eprintln!("cannot find the speakers: {error:#}");
    meetings.correct(|| Found::fail(record, &format!("{error:#}")))?;
    Ok(Outcome::Failed)
}

/// Tells the windows that a transcript or its speakers changed.
pub fn publish(app: &AppHandle, id: MeetingId) {
    let _ = app.emit(NAME, id);
}

#[tauri::command(async)]
pub fn speakers(meetings: State<SavedMeetings>, id: MeetingId) -> Result<View, String> {
    let read = || {
        let record = meetings.open(id)?;
        anyhow::Ok((speakers::labels(&record)?, review::notes(&record)?))
    };
    let read = read().map_err(|error| format!("RYM could not read the transcript: {error:#}."));
    let (labels, notes) = read?;
    let segments = labels.segments.into_iter().map(|(segment, label)| Segment {
        id: segment.id,
        start: segment.start.as_secs_f64(),
        end: segment.end.as_secs_f64(),
        place: segment.track.into(),
        text: segment.text,
        unclear: segment.unclear,
        speaker: label.speaker,
        sure: label.is_sure(),
        others: label.others,
        echo: label.echo,
        by_user: label.by_user,
    });
    Ok(View {
        segments: segments.collect(),
        people: labels.people.into_iter().map(Speaker::from).collect(),
        notes: notes.into_iter().map(Note::from).collect(),
    })
}

#[tauri::command(async)]
pub fn edit_speakers(app: AppHandle, id: MeetingId, edit: Edit) -> Result<(), String> {
    let meetings = app.state::<SavedMeetings>();
    let edited = meetings.correct(|| speakers::edit(&meetings.open(id)?, edit));
    publish(&app, id);
    edited.map_err(|error| format!("RYM could not save this: {error:#}."))
}
