//! Chooses the language model, and loads it when a mode needs it.
//!
//! The model is in the helper process `rym-language-model`, see `src/bin`.

mod helper;
mod protocol;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, ensure};
use rym::context::Place;
use rym::format::{Provider, Request};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::formatting::Prompt;
use crate::model::{display, name};
use crate::store::Store;
use helper::{Failure, Helper};
use protocol::Problem;

/// Emitted to every window with the new [`View`].
const LANGUAGE_MODEL_EVENT: &str = "language_model";

/// The name of the settings file.
const SETTINGS: &str = "language-model";

/// Enough to load a model and rewrite a whole page on a Mac half as fast as an M3 Pro. The user can
/// cancel earlier.
const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct LanguageModel {
    state: Mutex<Current>,
    /// Signals the end of `Activity::Busy`.
    settled: Condvar,
}

#[derive(Default)]
struct Current {
    activity: Activity,
    /// Why the last attempt to load or use a model failed, for Settings.
    failure: Option<String>,
    /// The app is exiting, so nothing may start.
    quitting: bool,
}

#[derive(Default)]
enum Activity {
    #[default]
    Unloaded,
    /// The helper holds the model at this path.
    Loaded(Helper, PathBuf),
    /// A thread loads or uses the model, and has the helper.
    Busy {
        loading: bool,
        /// Asks that thread to give up and to unload the model.
        unload: Arc<AtomicBool>,
    },
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    path: Option<PathBuf>,
}

#[derive(Clone, Serialize)]
pub struct View {
    /// The model that the user chose.
    model: Option<ModelView>,
    state: StateView,
    failure: Option<String>,
}

#[derive(Clone, Serialize)]
struct ModelView {
    name: String,
    path: String,
    size: Option<u64>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
enum StateView {
    Unloaded,
    Loading,
    Loaded,
}

impl LanguageModel {
    fn current(&self) -> MutexGuard<'_, Current> {
        self.state.lock().unwrap()
    }

    /// Waits until no thread has the helper.
    fn settle(&self) -> MutexGuard<'_, Current> {
        self.settled
            .wait_while(self.current(), |current| {
                matches!(current.activity, Activity::Busy { .. })
            })
            .unwrap()
    }

    /// Ends what the model does and frees its memory. Does not wait.
    fn unload(&self) {
        let mut current = self.current();
        current.failure = None;
        match &current.activity {
            Activity::Busy { unload, .. } => unload.store(true, Ordering::Relaxed),
            Activity::Loaded(..) => current.activity = Activity::Unloaded,
            Activity::Unloaded => {}
        }
    }

    /// Ends the helper before the app exits.
    pub fn release(&self) {
        self.current().quitting = true;
        self.unload();
        drop(self.settle());
    }
}

#[tauri::command]
pub fn language_model(app: AppHandle) -> View {
    view(&app)
}

/// Asks for a file and changes to that model.
#[tauri::command]
pub fn choose_language_model(window: WebviewWindow) {
    let app = window.app_handle().clone();
    app.dialog()
        .file()
        .set_parent(&window)
        .add_filter("GGUF model", &["gguf"])
        .pick_file(move |file| {
            if let Some(path) = file.and_then(|file| file.into_path().ok()) {
                thread::spawn(move || change(&app, &path));
            }
        });
}

#[tauri::command]
pub fn load_language_model(app: AppHandle) {
    thread::spawn(move || with_helper(&app, None, &|| false, |_| Ok(())));
}

#[tauri::command]
pub fn unload_language_model(app: AppHandle) {
    app.state::<LanguageModel>().unload();
    publish(&app);
}

/// Applies a mode with the chosen model, which it loads first if necessary.
pub fn provider(app: &AppHandle) -> Provider {
    let app = app.clone();
    Provider {
        timeout: TIMEOUT,
        ..Provider::new(Place::Local, move |request| format(&app, request))
    }
}

fn format(app: &AppHandle, request: &Request) -> Result<String> {
    let prompt = Prompt::new(&request.mode, &request.transcript, &request.context);
    let texts = request.transcript.len() + request.context.quoted().len();
    let cancelled = || request.is_cancelled();
    with_helper(app, None, &cancelled, |attempt| {
        let messages = helper::messages(prompt.task, prompt.examples, prompt.request);
        let Attempt { helper, give_up } = attempt;
        helper.generate(
            messages,
            helper::budget(texts),
            request.time_left(),
            give_up,
        )
    })
}

/// Loads the model at `path` and uses it from then on. The previous model stays the choice until
/// that has worked, but leaves the memory first, because two can be too much for this Mac.
fn change(app: &AppHandle, path: &Path) {
    let model = app.state::<LanguageModel>();
    model.unload();
    let saved = with_helper(app, Some(path), &|| false, |_| {
        // Before anyone else has a turn, who would load the previous model again.
        let path = Some(path.to_owned());
        let saved = app.state::<Store>().save(SETTINGS, &Saved { path });
        if saved.is_err() {
            model.unload();
        }
        Ok(saved)
    });
    if let Ok(Err(error)) = saved {
        model.current().failure = Some(format!("RYM cannot remember this model: {error:#}."));
    }
    publish(app);
}

/// The turn of one thread with the loaded model.
struct Attempt<'a> {
    helper: &'a mut Helper,
    give_up: &'a dyn Fn() -> bool,
}

/// Gives `work` the model at `path`, or else the chosen one, and loads it first if necessary. It waits
/// for whoever has the model now, so do not call it on the main thread. `cancelled` tells that nobody
/// waits for the result any more, which also ends the loading. The error is fit for the user.
fn with_helper<T>(
    app: &AppHandle,
    path: Option<&Path>,
    cancelled: &dyn Fn() -> bool,
    work: impl FnOnce(Attempt) -> Result<T, Failure>,
) -> Result<T> {
    let model = app.state::<LanguageModel>();
    let unload = Arc::new(AtomicBool::new(false));
    let unloading = || unload.load(Ordering::Relaxed);
    let give_up = || unloading() || cancelled();
    let (path, loaded) = {
        let mut current = model.settle();
        ensure!(!cancelled() && !current.quitting, STOPPED);
        // The choice can have changed during the wait.
        let path = path.map(Path::to_owned).or_else(|| chosen(app));
        let path = path.context("Choose a language model in Settings.")?;
        let loaded = match std::mem::take(&mut current.activity) {
            // macOS can end the helper to get its memory back.
            Activity::Loaded(helper, loaded) if loaded == path => helper.if_running(),
            _ => None,
        };
        current.failure = None;
        current.activity = Activity::Busy {
            loading: loaded.is_none(),
            unload: unload.clone(),
        };
        (path, loaded)
    };
    publish(app);
    let (helper, result) = match loaded.map_or_else(|| load(&path, give_up), Ok) {
        Ok(mut helper) => {
            if let Activity::Busy { loading, .. } = &mut model.current().activity {
                *loading = false;
            }
            publish(app);
            let result = work(Attempt {
                helper: &mut helper,
                give_up: &give_up,
            });
            (Some(helper), result)
        }
        Err(failure) => (None, Err(failure)),
    };

    let out_of_memory = matches!(result, Err(Failure::Problem(Problem::OutOfMemory)));
    let mut current = model.current();
    // With the lock, so that no request to unload it gets lost.
    let helper = helper.filter(|_| !unloading() && !out_of_memory);
    current.activity = match helper.and_then(Helper::if_running) {
        Some(helper) => Activity::Loaded(helper, path.clone()),
        None => Activity::Unloaded,
    };
    if let (Err(failure), Activity::Unloaded, false) = (&result, &current.activity, give_up()) {
        current.failure = Some(explain(failure, &path));
    }
    drop(current);
    model.settled.notify_all();
    publish(app);
    result.map_err(|failure| anyhow!(explain(&failure, &path)))
}

fn load(path: &Path, give_up: impl Fn() -> bool) -> Result<Helper, Failure> {
    let app = std::env::current_exe().map_err(|_| Failure::Stopped)?;
    Helper::load(&app.with_file_name("rym-language-model"), path, give_up)
}

const STOPPED: &str = "The language model was stopped.";

/// What to tell the user.
fn explain(failure: &Failure, path: &Path) -> String {
    let gigabytes = |bytes: u64| format!("{:.1} GB", bytes as f64 / 1e9);
    let problem = match failure {
        Failure::TimedOut => return "The language model took too long.".into(),
        Failure::Stopped => return "The language model stopped unexpectedly.".into(),
        Failure::Problem(problem) => problem,
    };
    let reason = match problem {
        Problem::Cancelled => return STOPPED.into(),
        Problem::TooLong => return "The text is too long for the language model.".into(),
        Problem::Endless => return "The language model did not come to an end.".into(),
        Problem::Failed => return "The language model failed.".into(),
        Problem::OutOfMemory => {
            return "The language model ran out of memory. Quit other apps, or choose a smaller \
                    model."
                .into();
        }
        Problem::Unreadable if !path.exists() => "the file is missing".into(),
        Problem::Unreadable => "macOS does not let RYM read the file".into(),
        Problem::NotGguf => "the file is not a GGUF model".into(),
        Problem::Damaged => "the file is incomplete or damaged".into(),
        Problem::Unsupported(kind) => format!("RYM does not support models of the kind “{kind}”"),
        Problem::NotChat => "it is not a chat model that takes instructions".into(),
        Problem::TooLarge { needed, limit } => format!(
            "it needs about {} of memory, and this Mac has {} for models",
            gigabytes(*needed),
            gigabytes(*limit)
        ),
    };
    format!("RYM cannot use {}: {reason}.", name(path))
}

fn chosen(app: &AppHandle) -> Option<PathBuf> {
    app.state::<Store>().load::<Saved>(SETTINGS).path
}

fn view(app: &AppHandle) -> View {
    let model = app.state::<LanguageModel>();
    let current = model.current();
    View {
        model: chosen(app).map(|path| ModelView {
            name: name(&path),
            path: display(&path),
            size: path.metadata().ok().map(|file| file.len()),
        }),
        state: match current.activity {
            Activity::Unloaded => StateView::Unloaded,
            Activity::Busy { loading: true, .. } => StateView::Loading,
            Activity::Busy { .. } | Activity::Loaded(..) => StateView::Loaded,
        },
        failure: current.failure.clone(),
    }
}

/// Shows the state at the time the main thread gets to it, so the last change always wins.
fn publish(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = handle.emit(LANGUAGE_MODEL_EVENT, view(&handle));
    });
}
