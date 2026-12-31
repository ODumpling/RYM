//! Saves meetings, transcribes them while they record or later, and deletes them.
//!
//! The settings and the files are apart from those of the history: another folder, another choice.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use rym::archive::{
    Archive, Ended, Heard, MeetingId, Recorder, Room, State as Saved, Step, Transcript,
};
use rym::live::Segment;
use rym::meeting::{Event, HostTime};
use rym::speech::Detector;
use rym::transcribe::Reading;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use crate::dictation::Dictation;
use crate::model::{self, Model};
use crate::store::Store;
use crate::{preview, show_settings};

/// The name of the settings file, and of the event with the new [`View`] for every window.
const NAME: &str = "archive";

/// Between two looks at the disk while a meeting records, which takes 0.3 MB meanwhile.
const LOOK: Duration = Duration::from_secs(5);
/// Between two updates of the windows while RYM transcribes.
const UPDATE: Duration = Duration::from_secs(2);

pub struct SavedMeetings {
    archive: Archive,
    store: Store,
    current: Mutex<Current>,
    /// Held while the windows get a new view, so that an old one never comes last.
    publishing: Mutex<()>,
}

#[derive(Default)]
struct Current {
    settings: Settings,
    /// The meetings that a thread transcribes or deletes. A transcript ends when its flag is set.
    working: BTreeMap<MeetingId, Arc<AtomicBool>>,
    /// The app is exiting, so nothing may start.
    quitting: bool,
    problem: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Settings {
    keep_audio: bool,
    /// Whether the user has read what RYM saves.
    explained: bool,
}

impl Default for Settings {
    /// The audio stays, because it is the only way to find out what a wrong or doubtful text should
    /// be. It is on this Mac only, and the user sees its size.
    fn default() -> Self {
        Self {
            keep_audio: true,
            explained: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    path: PathBuf,
    keep_audio: bool,
    problem: Option<String>,
    /// The newest first.
    meetings: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    /// Milliseconds since 1970.
    id: MeetingId,
    state: Saved,
    problem: Option<String>,
    ended: Option<Ended>,
    seconds: u64,
    settled: u64,
    missing: usize,
    /// The bytes of audio.
    audio: u64,
}

/// Call it before anything records. Opens Settings if a meeting was interrupted since the last start.
pub fn create(app: &AppHandle) -> Result<()> {
    let store = app.state::<Store>().inner().clone();
    let archive = Archive::new(rym::data_dir()?.join("meetings"));
    let recovered = archive.recover();
    let problem = recovered.as_ref().err();
    let problem = problem.map(|error| format!("RYM could not look for old meetings: {error:#}."));
    app.manage(SavedMeetings {
        archive,
        current: Mutex::new(Current {
            settings: store.load(NAME),
            problem,
            ..Current::default()
        }),
        publishing: Mutex::default(),
        store,
    });
    if recovered.map_or(true, |interrupted| !interrupted.is_empty()) {
        let handle = app.clone();
        app.run_on_main_thread(move || show_settings(&handle))?;
    }
    Ok(())
}

impl SavedMeetings {
    fn current(&self) -> MutexGuard<'_, Current> {
        self.current.lock().unwrap()
    }

    /// Saves the settings after this change.
    fn change(&self, change: impl FnOnce(&mut Settings)) {
        let mut current = self.current();
        let mut settings = current.settings;
        change(&mut settings);
        match self.store.save(NAME, &settings) {
            Ok(()) => current.settings = settings,
            Err(error) => {
                current.problem = Some(format!("RYM could not change this setting: {error:#}."));
            }
        }
    }

    fn view(&self) -> View {
        let meetings = self.archive.list();
        let current = self.current();
        let error = meetings.as_ref().err();
        let error = error.map(|error| format!("RYM could not read the meetings: {error:#}."));
        let row = |meeting: rym::archive::Meeting| Row {
            id: meeting.id,
            state: match meeting.state {
                // It could not even save that it failed, such as on a full disk.
                Saved::Recording | Saved::Processing
                    if !current.working.contains_key(&meeting.id) =>
                {
                    Saved::Interrupted
                }
                state => state,
            },
            problem: meeting.problem,
            ended: meeting.ended,
            seconds: meeting.length.as_secs(),
            settled: meeting.settled.as_secs(),
            missing: meeting.missing,
            audio: meeting.audio,
        };
        View {
            path: self.archive.dir().into(),
            keep_audio: current.settings.keep_audio,
            problem: error.or(current.problem.clone()),
            meetings: meetings.into_iter().flatten().map(row).collect(),
        }
    }

    /// Lets no transcript go on before the app exits. What has no text yet is transcribed when the
    /// user wants that at the next start.
    pub fn release(&self) {
        let mut current = self.current();
        current.quitting = true;
        for ended in current.working.values() {
            ended.store(true, Ordering::Relaxed);
        }
    }

    /// Ends the transcript, if one is made, and waits for that. None starts until the result is
    /// dropped.
    fn reserve(&self, id: MeetingId) -> Reserved<'_> {
        loop {
            let mut current = self.current();
            let Some(ended) = current.working.get(&id) else {
                current.working.insert(id, Arc::default());
                return Reserved(self, id);
            };
            ended.store(true, Ordering::Relaxed);
            drop(current);
            thread::sleep(Duration::from_millis(10));
        }
    }
}

struct Reserved<'a>(&'a SavedMeetings, MeetingId);

impl Drop for Reserved<'_> {
    fn drop(&mut self) {
        self.0.current().working.remove(&self.1);
    }
}

fn publish(app: &AppHandle) {
    let meetings = app.state::<SavedMeetings>();
    let _publishing = meetings.publishing.lock().unwrap();
    let _ = app.emit(NAME, meetings.view());
}

/// Before the first meeting, says what RYM saves, where and for how long. Returns false if the user
/// does not want that. Opens Settings, where the rest is, and waits for the answer, so do not call it
/// on the main thread.
pub fn explain(app: &AppHandle) -> bool {
    let meetings = app.state::<SavedMeetings>();
    let settings = meetings.current().settings;
    if settings.explained {
        return true;
    }
    let audio = if settings.keep_audio {
        "The audio stays there after RYM has transcribed it, so that you can check the text."
    } else {
        "RYM deletes the audio once all of it is transcribed. If a part fails, the audio stays until \
         you retry or delete it."
    };
    let (shown, is_shown) = mpsc::channel();
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        show_settings(&handle);
        let _ = shown.send(());
    });
    let _ = is_shown.recv();
    let mut question = app
        .dialog()
        .message(format!(
            "RYM records your microphone and what you hear on this Mac, and writes a transcript. Both \
             stay on this Mac. An hour of audio takes about {} MB.\n\n{audio} You can change that, and \
             delete each meeting, in Settings.\n\nAsk the others before you record them.",
            Room::BYTES_PER_SECOND * 3600 / 1_000_000,
        ))
        .title("RYM saves meetings on this Mac")
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Start Meeting".into(),
            "Cancel".into(),
        ));
    if let Some(settings) = app.get_webview_window("settings") {
        question = question.parent(&settings);
    }
    let agreed = question.blocking_show();
    if agreed {
        meetings.change(|settings| settings.explained = true);
    }
    agreed
}

/// A meeting that is being saved.
pub struct Recording {
    recorder: Recorder,
    looked: Option<Instant>,
}

/// Makes the files of a new meeting. Its clock starts now.
pub fn record(app: &AppHandle) -> Result<Recording> {
    let archive = &app.state::<SavedMeetings>().archive;
    if archive.room()? == Room::Full {
        bail!("The disk is almost full. Make room, then start the meeting again.");
    }
    let recorder = Recorder::new(archive.create()?, HostTime::now());
    Ok(Recording {
        recorder,
        looked: None,
    })
}

impl Recording {
    /// Transcribes from now on what is saved.
    pub fn follow(&self, app: &AppHandle) {
        work(app, self.recorder.id(), false);
    }

    /// Saves it. Returns the room on the disk when it is time to look at that. After an error, or
    /// without room, the meeting must end.
    pub fn on(&mut self, app: &AppHandle, event: &Event) -> Result<Option<Room>> {
        self.recorder.on(event)?;
        if self.looked.is_some_and(|looked| looked.elapsed() < LOOK) {
            return Ok(None);
        }
        self.looked = Some(Instant::now());
        app.state::<SavedMeetings>().archive.room().map(Some)
    }

    /// Call it once both inputs are released.
    pub fn end(self, app: &AppHandle, ended: Ended) -> Result<()> {
        let id = self.recorder.id();
        let meetings = app.state::<SavedMeetings>();
        let ended = self.recorder.end(HostTime::now(), ended);
        let ended = ended.and_then(|record| record.is_empty());
        let ended = match ended {
            Ok(false) => Ok(()),
            Ok(true) => {
                let _reserved = meetings.reserve(id);
                meetings.archive.delete(id)
            }
            Err(error) => {
                // The files still say that it records, so the transcript would wait for more. Without
                // one, the user can finish or discard the meeting once the disk works.
                drop(meetings.reserve(id));
                Err(error)
            }
        };
        publish(app);
        ended
    }
}

/// Transcribes a meeting in a thread until all is done. `again` is for one that was interrupted, has
/// failed or misses parts, and tries those too.
fn work(app: &AppHandle, id: MeetingId, again: bool) {
    let ended = Arc::new(AtomicBool::new(false));
    {
        let meetings = app.state::<SavedMeetings>();
        let mut current = meetings.current();
        if current.quitting || current.working.contains_key(&id) {
            return;
        }
        current.working.insert(id, ended.clone());
        current.problem = None;
    }
    let app = app.clone();
    thread::spawn(move || {
        let ended = || ended.load(Ordering::Relaxed);
        let meetings = app.state::<SavedMeetings>();
        while let Err(error) = transcribe(&app, id, again, &ended) {
            if ended() {
                break;
            }
            let record = meetings.archive.open(id);
            let records = record.as_ref().map(|record| record.state());
            if !again && matches!(records, Ok(Ok(Saved::Recording))) {
                // The sound is safe on the disk, and the reason can be gone until the end.
                thread::sleep(Duration::from_secs(1));
                continue;
            }
            eprintln!("cannot transcribe the meeting: {error:#}");
            if let Err(error) = record.and_then(|record| record.fail(&format!("{error:#}"))) {
                tell(&app, "RYM could not go on with the meeting", &error);
            }
            break;
        }
        let last = {
            let mut current = meetings.current();
            current.working.remove(&id);
            current.working.is_empty() && !current.quitting
        };
        publish(&app);
        if last && !preview::is_enabled(&app) {
            app.state::<Model>()
                .adjust(|transcriber| transcriber.release_live());
        }
    });
}

/// Returns early if `ended` says so.
fn transcribe(app: &AppHandle, id: MeetingId, again: bool, ended: &dyn Fn() -> bool) -> Result<()> {
    let meetings = app.state::<SavedMeetings>();
    let unmarked = |error: &anyhow::Error| eprintln!("no text is marked as unclear: {error:#}");
    let mut detector = Detector::load().inspect_err(unmarked).ok();
    let mut read = |samples: &[f32]| {
        // Whisper invents words for noise and music, and does not know that. The transcript goes on
        // without a mark if the detector fails.
        let heard = detector
            .as_mut()
            .map(|detector| detector.hears_speech(samples));
        let is_clear = heard.is_none_or(|heard| heard.inspect_err(unmarked).unwrap_or(true));
        let segments = read(app, samples, ended)?;
        Ok(segments.map(|segments| Heard { segments, is_clear }))
    };
    let record = meetings.archive.open(id)?;
    if again {
        // The user can have deleted it since the window showed the button.
        if record.meeting()?.audio == 0 {
            return Ok(());
        }
        record.resume()?;
    }
    let mut transcript = Transcript::new(record);
    publish(app);
    let mut published = Instant::now();
    loop {
        if ended() {
            return Ok(());
        }
        match transcript.step(&mut read)? {
            Step::Read | Step::Stopped => {}
            Step::Waiting => thread::sleep(Duration::from_millis(300)),
            Step::Finished => break,
        }
        if published.elapsed() >= UPDATE {
            publish(app);
            published = Instant::now();
        }
    }
    if again && transcript.retry(&mut read)? == Step::Stopped {
        return Ok(());
    }
    let keep_audio = meetings.current().settings.keep_audio;
    transcript.record().finish(keep_audio)
}

/// Reads one window with the speech model. A dictation comes first, from its first moment on: what was
/// read of the window is lost then, and it is read again after the dictation.
fn read(
    app: &AppHandle,
    samples: &[f32],
    ended: &dyn Fn() -> bool,
) -> Result<Option<Vec<Segment>>> {
    let model = app.state::<Model>();
    let dictation = app.state::<Dictation>();
    while !ended() {
        let gave_way = Cell::new(false);
        let must_stop = || {
            gave_way.set(gave_way.get() || ended() || dictation.has_takes());
            gave_way.get()
        };
        let text = model.preview(&must_stop, |transcriber, stop| {
            transcriber.read(samples, Reading::Everything, stop)
        });
        match text {
            Some(text) if !gave_way.get() => return text.map(Some),
            None if !gave_way.get() && !model::open(app)? => {
                bail!("RYM has no speech model. Choose or download one below, then try again")
            }
            _ => thread::sleep(Duration::from_millis(50)),
        }
    }
    Ok(None)
}

// These wait for the disk, so they do not run on the main thread.

#[tauri::command(async)]
pub fn archive(meetings: State<SavedMeetings>) -> View {
    meetings.view()
}

/// Whether the audio of a meeting stays once it is transcribed. Changes nothing for those that are.
#[tauri::command(async)]
pub fn keep_meeting_audio(app: AppHandle, keep: bool) {
    let meetings = app.state::<SavedMeetings>();
    meetings.change(|settings| settings.keep_audio = keep);
    publish(&app);
}

/// Goes on with a transcript that was interrupted or has failed, and tries what is missing again.
#[tauri::command]
pub fn resume_meeting(app: AppHandle, id: MeetingId) {
    work(&app, id, true);
}

/// Deletes everything about a meeting, if the user confirms it.
#[tauri::command]
pub fn delete_meeting(window: WebviewWindow, id: MeetingId) {
    let title = "Delete the meeting?";
    let message = "RYM deletes its audio and its transcript. You cannot undo this.";
    confirm(&window, title, message, "Delete Meeting", move |app| {
        let meetings = app.state::<SavedMeetings>();
        let _reserved = meetings.reserve(id);
        meetings.archive.delete(id)
    });
}

/// Deletes only the audio of a meeting, if the user confirms it.
#[tauri::command]
pub fn delete_meeting_audio(window: WebviewWindow, id: MeetingId) {
    let title = "Delete the audio?";
    let message = "The transcript stays, but RYM cannot transcribe any part of it again. You cannot \
                   undo this.";
    confirm(&window, title, message, "Delete Audio", move |app| {
        let meetings = app.state::<SavedMeetings>();
        let _reserved = meetings.reserve(id);
        meetings.archive.open(id)?.delete_audio()
    });
}

fn confirm(
    window: &WebviewWindow,
    title: &str,
    message: &str,
    action: &str,
    delete: impl FnOnce(&AppHandle) -> Result<()> + Send + 'static,
) {
    let app = window.app_handle().clone();
    app.dialog()
        .message(message)
        .title(title)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            action.into(),
            "Cancel".into(),
        ))
        .parent(window)
        .show(move |confirmed| {
            if confirmed {
                thread::spawn(move || match delete(&app) {
                    Ok(()) => publish(&app),
                    Err(error) => tell(&app, "RYM could not delete it", &error),
                });
            }
        });
}

fn tell(app: &AppHandle, failure: &str, error: &anyhow::Error) {
    let problem = format!("{failure}: {error:#}.");
    eprintln!("{problem}");
    app.state::<SavedMeetings>().current().problem = Some(problem);
    publish(app);
}
