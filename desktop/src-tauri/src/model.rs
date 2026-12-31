//! Chooses, downloads and loads the speech model.

use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use rym::audio::Clip;
use rym::transcribe::{self, Transcriber};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::dictation;
use crate::download::{self, Cancel, Download, Remote};
use crate::store::Store;

/// Emitted to every window with the new [`View`].
const MODEL_EVENT: &str = "model";

/// What Settings shows as the source of the download.
const SOURCE: &str = "huggingface.co/ggerganov/whisper.cpp";

/// The publisher's size and SHA-256 for `transcribe::default_model`, at the last commit that
/// changed the repository, so the file behind the URL stays the same.
/// <https://huggingface.co/api/models/ggerganov/whisper.cpp/tree/main>
const DEFAULT: Remote = Remote {
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin",
    size: 574_041_195,
    sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
};

#[derive(Default)]
pub struct Model {
    state: Mutex<Current>,
    /// Signals the end of `Activity::Loading`.
    loaded: Condvar,
    transcriber: Mutex<Option<Transcriber>>,
}

#[derive(Default)]
struct Current {
    activity: Activity,
    /// The model in `Model::transcriber`.
    path: Option<PathBuf>,
    failure: Option<Failure>,
}

#[derive(Default)]
enum Activity {
    #[default]
    Idle,
    Downloading {
        received: u64,
        cancel: Cancel,
    },
    /// Must end before the app may exit.
    Loading(PathBuf),
    /// The app is exiting, so nothing may start.
    Quitting,
}

struct Failure {
    path: PathBuf,
    message: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    /// `None` is the default model.
    path: Option<PathBuf>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    in_use: Option<FileView>,
    activity: ActivityView,
    failure: Option<FailureView>,
    default: DefaultView,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FailureView {
    message: String,
    /// It belongs next to the default model.
    of_default: bool,
}

#[derive(Clone, Serialize)]
struct FileView {
    name: String,
    path: String,
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum ActivityView {
    Idle,
    Downloading { received: u64 },
    Loading { name: String },
}

#[derive(Clone, Serialize)]
struct DefaultView {
    name: String,
    folder: String,
    source: &'static str,
    size: u64,
    state: DefaultState,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
enum DefaultState {
    Missing,
    Installed,
    Chosen,
}

impl Model {
    fn current(&self) -> MutexGuard<'_, Current> {
        self.state.lock().unwrap()
    }

    /// Transcribes with the model that is loaded at that time.
    pub fn transcribe(&self, clip: &Clip) -> Result<String> {
        // A panic in an earlier take does not make the model unusable.
        let mut transcriber = self
            .transcriber
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        transcriber
            .as_mut()
            .context("no speech model is loaded")?
            .transcribe(clip)
    }

    /// Waits for a model that is loading, then releases the model before the app exits.
    pub fn release(&self) {
        let mut current = self.wait_for_loading();
        if let Activity::Downloading { cancel, .. } = &current.activity {
            cancel.cancel();
        }
        current.activity = Activity::Quitting;
        drop(current);
        self.replace(None);
    }

    fn wait_for_loading(&self) -> MutexGuard<'_, Current> {
        self.loaded
            .wait_while(self.current(), |current| {
                matches!(current.activity, Activity::Loading(_))
            })
            .unwrap()
    }

    fn replace(&self, new: Option<Transcriber>) {
        let mut transcriber = self
            .transcriber
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let old = std::mem::replace(&mut *transcriber, new);
        drop(transcriber);
        drop(old);
    }
}

#[tauri::command]
pub fn model(app: AppHandle) -> Result<View, String> {
    view(&app).map_err(|error| format!("{error:#}"))
}

/// Asks for a file and changes to that model.
#[tauri::command]
pub fn choose_model(window: WebviewWindow) {
    let app = window.app_handle().clone();
    app.dialog()
        .file()
        .set_parent(&window)
        .add_filter("whisper.cpp model", &["bin"])
        .pick_file(move |file| {
            if let Some(path) = file.and_then(|file| file.into_path().ok()) {
                change(&app, path);
            }
        });
}

#[tauri::command]
pub fn use_default_model(app: AppHandle) -> Result<(), String> {
    let path = transcribe::default_model().map_err(|error| format!("{error:#}"))?;
    change(&app, path);
    Ok(())
}

/// Downloads the default model and changes to it.
#[tauri::command]
pub fn download_model(app: AppHandle) {
    thread::spawn(move || {
        let path = match transcribe::default_model() {
            Ok(path) => path,
            Err(error) => return eprintln!("{error:#}"),
        };
        let model = app.state::<Model>();
        let download = {
            let mut current = model.current();
            if !matches!(current.activity, Activity::Idle) {
                return;
            }
            current.failure = None;
            Download::start(DEFAULT).map(|(download, cancel)| {
                let received = 0;
                current.activity = Activity::Downloading { received, cancel };
                download
            })
        };
        publish(&app);
        let mut published = Instant::now();
        let saved = download.and_then(|download| {
            download.save(&path, |bytes| {
                if let Activity::Downloading { received, .. } = &mut model.current().activity {
                    *received = bytes;
                }
                if published.elapsed() > Duration::from_millis(100) {
                    published = Instant::now();
                    publish(&app);
                }
            })
        });
        let mut current = model.current();
        if let Activity::Quitting = current.activity {
            return;
        }
        current.activity = match saved {
            Ok(true) => Activity::Loading(path.clone()),
            _ => Activity::Idle,
        };
        if let Err(error) = &saved {
            current.failure = Some(Failure {
                message: format!("The download failed: {error:#}."),
                path: path.clone(),
            });
        }
        drop(current);
        publish(&app);
        if let Ok(true) = saved {
            adopt(&app, path);
        }
    });
}

#[tauri::command]
pub fn cancel_download(model: State<Model>) {
    if let Activity::Downloading { cancel, .. } = &model.current().activity {
        cancel.cancel();
    }
}

/// Makes sure that a model is loaded: the chosen one, or else the default. Returns false if there
/// is none. It waits, so do not call it on the main thread.
pub fn open(app: &AppHandle) -> Result<bool> {
    let model = app.state::<Model>();
    let default = transcribe::default_model()?;
    let chosen = {
        let mut current = model.wait_for_loading();
        if current.path.is_some() {
            return Ok(true);
        }
        if !matches!(current.activity, Activity::Idle) {
            return Ok(false);
        }
        let chosen = chosen(app)?;
        download::clean_up(&default);
        if chosen == default && !default.is_file() {
            return Ok(false);
        }
        current.activity = Activity::Loading(chosen.clone());
        chosen
    };
    publish(app);
    let mut opened = load(&chosen);
    let mut path = chosen.clone();
    let mut message = opened.as_ref().err().cloned();
    if opened.is_err() && chosen != default && default.is_file() {
        opened = load(&default);
        path = default;
    }
    let opened = opened.ok();
    if let (Some(message), Some(_)) = (&mut message, &opened) {
        message.push_str(" RYM uses the default model instead.");
    }
    let failure = message.map(|message| Failure {
        path: chosen,
        message,
    });
    Ok(finish(app, opened.map(|new| (new, path)), failure))
}

/// Changes to the model at `path`, in a worker.
fn change(app: &AppHandle, path: PathBuf) {
    {
        let model = app.state::<Model>();
        let mut current = model.current();
        if !matches!(current.activity, Activity::Idle) {
            return;
        }
        current.failure = None;
        current.activity = Activity::Loading(path.clone());
    }
    publish(app);
    let app = app.clone();
    thread::spawn(move || adopt(&app, path));
}

/// Loads the model at `path` and uses it from then on. The previous model stays in use and stays
/// the choice until that has worked. Call it during `Activity::Loading`.
fn adopt(app: &AppHandle, path: PathBuf) {
    let (new, message) = match load(&path) {
        Ok(new) => {
            let message = choose(app, &path).err().map(|error| {
                format!("RYM uses this model until you quit, but cannot remember it: {error:#}.")
            });
            (Some((new, path.clone())), message)
        }
        Err(message) => (None, Some(message)),
    };
    let failure = message.map(|message| Failure { path, message });
    if finish(app, new, failure) {
        dictation::start(app, false);
    }
}

/// Ends `Activity::Loading`. Returns whether a model is loaded.
fn finish(app: &AppHandle, new: Option<(Transcriber, PathBuf)>, failure: Option<Failure>) -> bool {
    let model = app.state::<Model>();
    let path = new.map(|(transcriber, path)| {
        model.replace(Some(transcriber));
        path
    });
    let mut current = model.current();
    current.activity = Activity::Idle;
    current.path = path.or(current.path.take());
    current.failure = failure;
    let loaded = current.path.is_some();
    drop(current);
    model.loaded.notify_all();
    publish(app);
    loaded
}

/// Returns what to tell the user if it fails.
fn load(path: &Path) -> Result<Transcriber, String> {
    let loaded = (|| {
        ensure!(path.exists(), "the file is missing");
        Transcriber::load(path)
    })();
    loaded.map_err(|error| {
        eprintln!("{error:#}");
        // The first cause, because the message on top repeats the path.
        let mut causes = error.chain();
        let cause = causes.nth(1).unwrap_or(error.root_cause());
        format!("RYM cannot use {}: {cause}.", name(path))
    })
}

fn chosen(app: &AppHandle) -> Result<PathBuf> {
    let Saved { path } = app.state::<Store>().load("model");
    path.map_or_else(transcribe::default_model, Ok)
}

fn choose(app: &AppHandle, path: &Path) -> Result<()> {
    let path = (path != transcribe::default_model()?).then(|| path.to_owned());
    app.state::<Store>().save("model", &Saved { path })
}

fn view(app: &AppHandle) -> Result<View> {
    let default = transcribe::default_model()?;
    let chosen = chosen(app)?;
    let model = app.state::<Model>();
    let current = model.current();
    let in_use = current.path.as_ref();
    let failure = current.failure.as_ref();
    let failed = || failure.is_some_and(|failure| failure.path == default);
    let complete = || {
        default
            .metadata()
            .is_ok_and(|file| file.len() == DEFAULT.size)
    };
    let state = if in_use == Some(&default) && chosen == default {
        DefaultState::Chosen
    } else if in_use == Some(&default) || complete() && !failed() {
        DefaultState::Installed
    } else {
        DefaultState::Missing
    };
    Ok(View {
        in_use: in_use.map(|path| FileView {
            name: name(path),
            path: display(path),
        }),
        activity: match &current.activity {
            Activity::Idle | Activity::Quitting => ActivityView::Idle,
            Activity::Downloading { received, .. } => ActivityView::Downloading {
                received: *received,
            },
            Activity::Loading(path) => ActivityView::Loading { name: name(path) },
        },
        failure: failure.map(|failure| FailureView {
            message: failure.message.clone(),
            of_default: failure.path == default,
        }),
        default: DefaultView {
            name: name(&default),
            folder: display(default.parent().unwrap_or(&default)),
            source: SOURCE,
            size: DEFAULT.size,
            state,
        },
    })
}

pub fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Shortens the home folder to `~`.
pub fn display(path: &Path) -> String {
    let home = std::env::home_dir();
    match home.and_then(|home| path.strip_prefix(home).ok().map(Path::to_owned)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// Shows the state at the time the main thread gets to it, so the last change always wins.
fn publish(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || match view(&handle) {
        Ok(view) => {
            let _ = handle.emit(MODEL_EVENT, view);
        }
        Err(error) => eprintln!("{error:#}"),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_download_is_the_default_model() {
        let path = transcribe::default_model().unwrap();
        assert!(DEFAULT.url.ends_with(&format!("/{}", name(&path))));
    }
}
