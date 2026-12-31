//! Chooses the language model, and loads it when a mode needs it.
//!
//! The model is in the helper process `rym-language-model`, see `src/bin`.

mod helper;
mod prompt;
mod protocol;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::model::{display, name};
use crate::store::Store;
use helper::{Failure, Helper};
use protocol::Problem;

/// Emitted to every window with the new [`View`].
const LANGUAGE_MODEL_EVENT: &str = "language_model";

/// The name of the settings file.
const SETTINGS: &str = "language-model";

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
    /// The app is exiting, so nothing may start.
    Quitting,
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
            Activity::Unloaded | Activity::Quitting => {}
        }
    }

    /// Ends the helper before the app exits.
    pub fn release(&self) {
        self.unload();
        self.settle().activity = Activity::Quitting;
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
    if let Some(path) = chosen(&app) {
        thread::spawn(move || with_helper(&app, &path, |_, _| Ok(())));
    }
}

#[tauri::command]
pub fn unload_language_model(app: AppHandle) {
    app.state::<LanguageModel>().unload();
    publish(&app);
}

/// Has the chosen model edit `transcript`, and loads the model first if necessary. See
/// [`prompt::messages`] for the first arguments. Returns the whole text, or an error that is fit for
/// the user. It waits, so do not call it on the main thread.
#[expect(dead_code, reason = "the formatting step of #13 will call it")]
pub fn edit(
    app: &AppHandle,
    instructions: &str,
    examples: &[(String, String)],
    transcript: &str,
    timeout: Duration,
    cancelled: impl Fn() -> bool,
) -> Result<String> {
    let path = chosen(app).context("Choose a language model in Settings.")?;
    let messages = prompt::messages(instructions, examples, transcript);
    // Far more than an edited text needs. A model that repeats itself never stops.
    let max_tokens = 256 + transcript.len() as u32 / 2;
    with_helper(app, &path, |helper, unload| {
        let cancelled = || cancelled() || unload();
        helper.generate(messages, max_tokens, timeout, cancelled)
    })
    .map_err(|failure| anyhow::Error::msg(explain(&failure, &path)))
}

/// Loads the model at `path` and uses it from then on. The previous model stays the choice until
/// that has worked, but leaves the memory first, because two can be too much for this Mac.
fn change(app: &AppHandle, path: &Path) {
    let model = app.state::<LanguageModel>();
    model.unload();
    if with_helper(app, path, |_, _| Ok(())).is_err() {
        return;
    }
    let path = Some(path.to_owned());
    if let Err(error) = app.state::<Store>().save(SETTINGS, &Saved { path }) {
        model.unload();
        model.current().failure = Some(format!("RYM cannot remember this model: {error:#}."));
    }
    publish(app);
}

/// Gives `work` the model at `path`, and loads it first if necessary. The second argument of `work`
/// tells whether to give up.
fn with_helper<T>(
    app: &AppHandle,
    path: &Path,
    work: impl FnOnce(&mut Helper, &dyn Fn() -> bool) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let model = app.state::<LanguageModel>();
    let unload = Arc::new(AtomicBool::new(false));
    let give_up = || unload.load(Ordering::Relaxed);
    let loaded = {
        let mut current = model.settle();
        let loaded = match std::mem::take(&mut current.activity) {
            Activity::Quitting => {
                current.activity = Activity::Quitting;
                return Err(Failure::Problem(Problem::Cancelled));
            }
            // macOS can end the helper to get its memory back.
            Activity::Loaded(helper, loaded) if loaded == path => helper.if_running(),
            _ => None,
        };
        current.failure = None;
        current.activity = Activity::Busy {
            loading: loaded.is_none(),
            unload: unload.clone(),
        };
        loaded
    };
    publish(app);
    let (helper, result) = match loaded.map_or_else(|| load(path, give_up), Ok) {
        Ok(mut helper) => {
            if let Activity::Busy { loading, .. } = &mut model.current().activity {
                *loading = false;
            }
            publish(app);
            let result = work(&mut helper, &give_up);
            (Some(helper), result)
        }
        Err(failure) => (None, Err(failure)),
    };

    let out_of_memory = matches!(result, Err(Failure::Problem(Problem::OutOfMemory)));
    let helper = helper.filter(|_| !give_up() && !out_of_memory);
    let mut current = model.current();
    current.activity = match helper.and_then(Helper::if_running) {
        Some(helper) => Activity::Loaded(helper, path.to_owned()),
        None => Activity::Unloaded,
    };
    if let (Err(failure), Activity::Unloaded, false) = (&result, &current.activity, give_up()) {
        current.failure = Some(explain(failure, path));
    }
    drop(current);
    model.settled.notify_all();
    publish(app);
    result
}

fn load(path: &Path, give_up: impl Fn() -> bool) -> Result<Helper, Failure> {
    let app = std::env::current_exe().map_err(|_| Failure::Stopped)?;
    Helper::load(&app.with_file_name("rym-language-model"), path, give_up)
}

/// What to tell the user.
fn explain(failure: &Failure, path: &Path) -> String {
    let gigabytes = |bytes: u64| format!("{:.1} GB", bytes as f64 / 1e9);
    let problem = match failure {
        Failure::TimedOut => return "The language model took too long.".into(),
        Failure::Stopped => return "The language model stopped unexpectedly.".into(),
        Failure::Problem(problem) => problem,
    };
    let reason = match problem {
        Problem::Cancelled => return "The language model was stopped.".into(),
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
            Activity::Unloaded | Activity::Quitting => StateView::Unloaded,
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
