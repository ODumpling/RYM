//! Starts, pauses and releases the engine.

use std::ffi::OsString;
use std::fmt::Display;
use std::io::{self, Write};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use core_foundation::runloop::{CFRunLoop, kCFRunLoopDefaultMode};
use rym::audio::{self, Clip, Microphone, Source};
use rym::claim::Claim;
use rym::context;
use rym::engine::{Engine, Event};
use rym::format::Formatter;
use rym::paste;
use rym::quiet::quiet;
use rym::transcribe::Language;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::apps::{self, Picker};
use crate::formatting::{self, LastTranscript};
use crate::history::History;
use crate::model;
use crate::modes::Modes;
use crate::shortcuts::ShortcutSettings;
use crate::status::{Status, Takes};
use crate::store::Store;
use crate::vocabulary::Vocabulary;
use crate::{early, microphone, overlay, permissions, place, preview, tray};

/// Emitted to every window with the new [`Status`].
const STATUS_EVENT: &str = "status";

#[derive(Default)]
pub struct Dictation(Mutex<Phase>);

enum Phase {
    /// The problems that kept the engine from starting. Empty if only permissions are missing.
    Stopped(Vec<String>),
    /// Shutting the engine down, because macOS took a permission away.
    Draining,
    /// macOS took a permission away while the engine ran, or did not honor one.
    RelaunchRequired,
    Checking,
    /// Loading the model, which must end before the app may exit.
    Loading,
    Running(Engine, Takes),
    /// The app is exiting, so nothing may start.
    Quitting,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    paused: bool,
}

impl Default for Phase {
    fn default() -> Self {
        Self::Stopped(Vec::new())
    }
}

impl Dictation {
    fn phase(&self) -> MutexGuard<'_, Phase> {
        self.0.lock().unwrap()
    }

    pub fn status(&self) -> Status {
        match &*self.phase() {
            Phase::Stopped(problems) => Status::SetupRequired {
                problems: problems.clone(),
            },
            Phase::Draining | Phase::RelaunchRequired => Status::RelaunchRequired,
            Phase::Checking | Phase::Loading | Phase::Quitting => Status::Starting,
            Phase::Running(_, takes) => takes.status(),
        }
    }

    /// Whether a take is not over yet, also while dictation is paused.
    pub fn has_takes(&self) -> bool {
        matches!(&*self.phase(), Phase::Running(_, takes) if takes.any())
    }

    /// Runs `ask` if the engine runs.
    pub fn engine<T>(&self, ask: impl FnOnce(&Engine) -> T) -> Option<T> {
        match &*self.phase() {
            Phase::Running(engine, _) => Some(ask(engine)),
            _ => None,
        }
    }

    /// Releases the microphone and the hotkey before the app exits. Call it on the main
    /// thread. It keeps the run loop going, because a delivery needs it.
    pub fn release(&self) {
        loop {
            match &mut *self.phase() {
                Phase::Loading | Phase::Draining => {}
                Phase::Running(engine, _) => engine.shutdown(),
                phase => {
                    *phase = Phase::Quitting;
                    return;
                }
            }
            let slice = Duration::from_millis(20);
            CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, slice, true);
        }
    }
}

#[tauri::command]
pub fn status(dictation: State<Dictation>) -> Status {
    dictation.status()
}

#[tauri::command]
pub fn start_dictation(app: AppHandle) {
    start(&app, false);
}

#[tauri::command]
pub fn set_paused(app: AppHandle, paused: bool) {
    pause(&app, paused);
}

/// Checks the setup, loads the model and starts the engine. Does nothing if it already started.
/// With `show_problems`, a problem opens the window at Home.
pub fn start(app: &AppHandle, show_problems: bool) {
    match &mut *app.state::<Dictation>().phase() {
        phase @ Phase::Stopped(_) => *phase = Phase::Checking,
        _ => return,
    }
    publish(app);
    let app = app.clone();
    thread::spawn(move || {
        let show = || {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || place::open(&handle, place::HOME));
        };
        let allowed = permissions::allowed(&app);
        // At once, because a new model can take many seconds to load.
        let shown = show_problems && !matches!(allowed, Ok(true));
        if shown {
            show();
        }
        let next = match open(&app, allowed) {
            Ok((events, claim)) => {
                log("ready");
                for event in events {
                    log(&event);
                    overlay::on(&app, &event);
                    preview::on(&app, &event);
                    app.state::<History>().on(&event);
                    app.state::<LastTranscript>().on(&event);
                    if let Phase::Running(_, takes) = &mut *app.state::<Dictation>().phase() {
                        takes.on(event);
                    }
                    publish(&app);
                }
                // The events end once the engine has released the hotkey.
                drop(claim);
                match &*app.state::<Dictation>().phase() {
                    Phase::Draining => Phase::RelaunchRequired,
                    _ => Phase::Stopped(vec!["Dictation stopped unexpectedly.".into()]),
                }
            }
            Err(phase) => {
                if show_problems && !shown {
                    show();
                }
                phase
            }
        };
        enter(&app, next);
        // A permission can have arrived since `open` read them.
        permissions::recheck(&app);
    });
}

/// For the tests and for `tauri dev`. Finder discards it. Unlike `eprintln`, it goes on without a
/// terminal.
pub fn log(line: impl Display) {
    let _ = writeln!(io::stderr(), "{line}");
}

/// Starts the engine once every permission is there, and stops it when one is gone.
pub fn follow_permissions(app: &AppHandle, complete: bool) {
    match &mut *app.state::<Dictation>().phase() {
        Phase::Stopped(problems) if complete && problems.is_empty() => {}
        // Dropping the engine shuts it down.
        phase @ Phase::Running(..) if !complete => *phase = Phase::Draining,
        _ => return,
    }
    publish(app);
    // Does nothing while the engine shuts down.
    start(app, false);
}

/// Whether takes come from the microphone, or from the WAV file that stands in for it.
pub fn uses_microphone() -> bool {
    audio_file().is_none()
}

fn audio_file() -> Option<OsString> {
    std::env::var_os("RYM_AUDIO_FILE")
}

/// A pause lasts until it is resumed, also across a restart of the app.
pub fn pause(app: &AppHandle, paused: bool) {
    if let Phase::Running(engine, _) = &*app.state::<Dictation>().phase() {
        if paused {
            engine.pause();
        } else {
            engine.resume();
        }
        if let Err(error) = app.state::<Store>().save("dictation", &Saved { paused }) {
            eprintln!("{error:#}");
        }
    }
}

/// Returns the phase to enter if the engine cannot start. Keep the claim until the events end.
fn open(app: &AppHandle, allowed: anyhow::Result<bool>) -> Result<(Receiver<Event>, Claim), Phase> {
    let problem = |error: anyhow::Error| Phase::Stopped(vec![format!("{error:#}")]);
    let allowed = allowed.map_err(problem)?;

    if !enter(app, Phase::Loading) {
        return Err(Phase::Quitting);
    }
    // No other app can have it, see `claim_instance`.
    let claim = if allowed { Claim::take() } else { Ok(None) };
    let Saved { paused } = app.state::<Store>().load("dictation");
    let early = match claim {
        Ok(Some(_)) if !paused => early::listen(app),
        _ => None,
    };
    // Also without the permissions, so that Settings can show whether the model works.
    if !model::open(app).map_err(problem)? {
        let problem = "Choose or download a speech model below.";
        return Err(Phase::Stopped(vec![problem.into()]));
    }
    if !allowed {
        return Err(Phase::Stopped(Vec::new()));
    }
    let Some(claim) = claim.map_err(problem)? else {
        let problem =
            "“rym run” is dictating in a terminal. Quit it there, then choose Check Again.";
        return Err(Phase::Stopped(vec![problem.into()]));
    };
    let source: Box<dyn Source> = match audio_file() {
        Some(path) => Box::new(Clip::from_wav(path.as_ref()).map_err(problem)?),
        None => {
            let handle = app.clone();
            let chosen = move || microphone::chosen(&handle);
            Box::new(quiet(Microphone::choosing(audio::default_host(), chosen)))
        }
    };
    // Of the last transcript, which is the one that a provider is for.
    let language = Arc::new(Mutex::new(Language::default()));
    let (handle, heard) = (app.clone(), language.clone());
    let transcribe = move |clip: &Clip| {
        let (text, language) = model::transcribe(&handle, clip)?;
        *heard.lock().unwrap() = language;
        Ok(text)
    };
    let vocabulary = app.clone();
    let (providers, modes) = (app.clone(), app.clone());
    let formatter = Formatter {
        mode: Box::new(Picker(app.clone())),
        correct: Box::new(move |text| vocabulary.state::<Vocabulary>().apply(text)),
        provider: Box::new(move |mode| {
            formatting::provider(&providers, mode, *language.lock().unwrap())
        }),
        context: Arc::new(context::read),
        consent: Box::new(move |mode| modes.state::<Modes>().access(&mode.id)),
    };
    let (engine, events) = Engine::with_formatter(source, formatter, transcribe, paste::aim);
    if paused {
        engine.pause();
    }
    drop(early);
    let watching = app.state::<ShortcutSettings>().with(|shortcuts| {
        engine.watch_hotkey(shortcuts)?;
        enter(app, Phase::Running(engine, Takes::new(paused)));
        anyhow::Ok(())
    });
    if let Err(error) = watching {
        events.iter().for_each(drop);
        eprintln!("{error:#}");
        return Err(Phase::RelaunchRequired);
    }
    // The model took a moment to load, and a permission can be gone since.
    permissions::recheck(app);
    Ok((events, claim))
}

/// Returns false if the app is exiting.
fn enter(app: &AppHandle, next: Phase) -> bool {
    match &mut *app.state::<Dictation>().phase() {
        Phase::Quitting => return false,
        phase => *phase = next,
    }
    publish(app);
    true
}

/// Shows the status at the time the main thread gets to it, so the last change always wins.
pub fn publish(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let status = handle.state::<Dictation>().status();
        tray::show(&handle, &status);
        // A take can have used up the mode that was chosen for it.
        apps::show(&handle);
        let _ = handle.emit(STATUS_EVENT, status);
    });
}
