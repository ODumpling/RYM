//! Starts, pauses and releases the engine.

use std::sync::mpsc::Receiver;
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use core_foundation::runloop::{CFRunLoop, kCFRunLoopDefaultMode};
use rym::audio::{self, Clip, Microphone, Source};
use rym::engine::{Engine, Event};
use rym::{hotkey, paste};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::history::History;
use crate::model::{self, Model};
use crate::shortcuts::ShortcutSettings;
use crate::status::{Status, Takes};
use crate::store::Store;
use crate::{overlay, show_settings, tray};

/// Emitted to every window with the new [`Status`].
const STATUS_EVENT: &str = "status";

#[derive(Default)]
pub struct Dictation(Mutex<Phase>);

enum Phase {
    /// The problems that kept the engine from starting.
    Stopped(Vec<String>),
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
            Phase::Checking | Phase::Loading | Phase::Quitting => Status::Starting,
            Phase::Running(_, takes) => takes.status(),
        }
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
                Phase::Loading => {}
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
/// With `show_problems`, a problem opens Settings.
pub fn start(app: &AppHandle, show_problems: bool) {
    match &mut *app.state::<Dictation>().phase() {
        phase @ Phase::Stopped(_) => *phase = Phase::Checking,
        _ => return,
    }
    publish(app);
    let app = app.clone();
    thread::spawn(move || {
        let problems = match open(&app) {
            Ok(events) => {
                for event in events {
                    overlay::on(&app, &event);
                    app.state::<History>().on(&event);
                    if let Phase::Running(_, takes) = &mut *app.state::<Dictation>().phase() {
                        takes.on(event);
                    }
                    publish(&app);
                }
                vec!["Dictation stopped unexpectedly.".into()]
            }
            Err(problems) => {
                if show_problems {
                    let handle = app.clone();
                    let _ = app.run_on_main_thread(move || show_settings(&handle));
                }
                problems
            }
        };
        enter(&app, Phase::Stopped(problems));
    });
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

fn open(app: &AppHandle) -> Result<Receiver<Event>, Vec<String>> {
    let problem = |error: anyhow::Error| vec![format!("{error:#}")];
    let audio_file = std::env::var_os("RYM_AUDIO_FILE");
    let mut problems = missing_permissions(audio_file.is_none());

    if !enter(app, Phase::Loading) {
        return Err(Vec::new());
    }
    // Also without the permissions, so that Settings can show whether the model works.
    if !model::open(app).map_err(problem)? {
        problems.insert(0, "Choose or download a speech model below.".into());
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let source: Box<dyn Source> = match audio_file {
        Some(path) => Box::new(Clip::from_wav(path.as_ref()).map_err(problem)?),
        None => Box::new(Microphone::default()),
    };
    let handle = app.clone();
    let transcribe = move |clip: &Clip| handle.state::<Model>().transcribe(clip);
    let (engine, events) = Engine::new(source, transcribe, paste::aim);
    let Saved { paused } = app.state::<Store>().load("dictation");
    if paused {
        engine.pause();
    }
    let watching = app.state::<ShortcutSettings>().with(|shortcuts| {
        engine.watch_hotkey(shortcuts)?;
        enter(app, Phase::Running(engine, Takes::new(paused)));
        anyhow::Ok(())
    });
    if let Err(error) = watching {
        events.iter().for_each(drop);
        return Err(problem(error));
    }
    Ok(events)
}

/// macOS asks for each permission the first time only.
fn missing_permissions(microphone: bool) -> Vec<String> {
    let permission = |pane: &str, purpose: &str| {
        format!("Allow RYM in System Settings > Privacy & Security > {pane} {purpose}.")
    };
    let mut problems = Vec::new();
    if microphone && audio::ensure_microphone_access().is_err() {
        problems.push(permission("Microphone", "to record your voice"));
    }
    if hotkey::ensure_access().is_err() {
        problems.push(permission("Input Monitoring", "to see the dictation key"));
    }
    if paste::ensure_access().is_err() {
        problems.push(permission("Accessibility", "to paste the text"));
    }
    problems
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
fn publish(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let status = handle.state::<Dictation>().status();
        tray::show(&handle, &status);
        let _ = handle.emit(STATUS_EVENT, status);
    });
}
