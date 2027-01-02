//! Chooses the language models, and loads each one when a mode needs it.
//!
//! There is one for each [`Slot`]. Each is in a helper process `rym-language-model` of its own, see
//! `src/bin`.

mod helper;
mod protocol;
mod summary;

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, ensure};
use rym::computer;
use rym::context::Place;
use rym::format::{Provider, Request};
use rym::mode::{Clean, CustomMode};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::formatting::{Prompt, cleanup};
use crate::library::{self, Asker, InUse, Memory, Purpose, name, publish};
use crate::process;
use crate::store::Store;
use helper::{Failure, Helper};
use protocol::Problem;
pub use summary::writer as summary_writer;

/// Enough to load a model and rewrite a whole page on a Mac half as fast as an M3 Pro. The user can
/// cancel earlier.
const TIMEOUT: Duration = Duration::from_secs(60);

/// How often a summary that waits for the model checks whether anybody still wants it.
const CHECK: Duration = Duration::from_millis(50);

/// What a language model is for. Each slot has its own model, so that no mode of the user and no summary
/// can reach S1-mini, which cannot follow them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// The modes of the user, and summaries.
    Formatting,
    /// The mode Clean. Only S1-mini fits here, and only here.
    Cleanup,
}

#[derive(Default)]
pub struct LanguageModels {
    formatting: LanguageModel,
    cleanup: LanguageModel,
}

/// The model of one slot.
#[derive(Default)]
struct LanguageModel {
    state: Mutex<Current>,
    /// Signals the end of `Activity::Busy`, and one take less in `takes`.
    settled: Condvar,
}

#[derive(Default)]
struct Current {
    activity: Activity,
    /// How many takes wait for the model. A summary gives way to them.
    takes: usize,
    /// Why the last attempt to load or use a model failed, for Settings.
    failure: Option<library::Failure>,
    /// The app is exiting, so nothing may start.
    quitting: bool,
}

#[derive(Default)]
enum Activity {
    #[default]
    Unloaded,
    /// The helper holds the model at this path.
    Loaded(Helper, PathBuf),
    /// A thread loads or uses the model at this path, and has the helper.
    Busy {
        path: PathBuf,
        loading: bool,
        /// For a take, which goes on until it is done.
        take: bool,
        /// Asks that thread to unload the model when it is done. If no take needs it, ends the loading.
        unload: Arc<AtomicBool>,
    },
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    path: Option<PathBuf>,
}

impl Slot {
    fn model(self, app: &AppHandle) -> &LanguageModel {
        let models = app.state::<LanguageModels>().inner();
        match self {
            Self::Formatting => &models.formatting,
            Self::Cleanup => &models.cleanup,
        }
    }

    fn purpose(self) -> Purpose {
        match self {
            Self::Formatting => Purpose::Formatting,
            Self::Cleanup => Purpose::Cleanup,
        }
    }

    /// The name of the settings file.
    fn settings(self) -> &'static str {
        match self {
            Self::Formatting => "language-model",
            Self::Cleanup => "cleanup-model",
        }
    }

    /// What to tell the user who has no model for this.
    fn missing(self) -> &'static str {
        match self {
            Self::Formatting => "Choose a language model in Settings.",
            Self::Cleanup => "Clean needs S1-mini. Download it from the model library in Settings.",
        }
    }
}

impl LanguageModels {
    /// Ends the helpers before the app exits, and what they do.
    pub fn release(&self) {
        self.formatting.release();
        self.cleanup.release();
    }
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

    /// Waits until it is the turn of `need`. A take goes before a summary, also before one that has waited
    /// longer.
    fn turn(&self, need: &Need) -> Result<MutexGuard<'_, Current>> {
        let current = match need {
            Need::Take(_) => {
                self.current().takes += 1;
                let mut current = self.settle();
                current.takes -= 1;
                self.settled.notify_all();
                current
            }
            Need::Chosen | Need::New(..) => self.settle(),
            Need::Summary { dictates, .. } => loop {
                if dictates() && !need.is_cancelled() {
                    thread::sleep(CHECK);
                    continue;
                }
                let others = |current: &mut Current| {
                    current.takes > 0 || matches!(current.activity, Activity::Busy { .. })
                };
                let waited = self
                    .settled
                    .wait_timeout_while(self.current(), CHECK, others);
                let (mut current, _) = waited.unwrap();
                if need.is_cancelled() || !others(&mut current) {
                    break current;
                }
            },
        };
        ensure!(!need.is_cancelled() && !current.quitting, STOPPED);
        Ok(current)
    }

    /// Frees the memory of the model, once a take that needs it is done. Does not wait.
    fn unload(&self) {
        let mut current = self.current();
        current.failure = None;
        match &current.activity {
            Activity::Busy { unload, .. } => unload.store(true, Ordering::Relaxed),
            Activity::Loaded(..) => current.activity = Activity::Unloaded,
            Activity::Unloaded => {}
        }
    }

    fn release(&self) {
        self.current().quitting = true;
        self.unload();
        drop(self.settle());
    }
}

/// Loads the chosen model, in a worker.
pub fn load_now(app: &AppHandle, slot: Slot) {
    let app = app.clone();
    thread::spawn(move || with_helper(&app, slot, Need::Chosen, |_| Ok(())));
}

pub fn unload(app: &AppHandle, slot: Slot) {
    slot.model(app).unload();
    publish(app);
}

/// Applies a mode of the user with the chosen model, which it loads first if necessary.
pub fn provider(app: &AppHandle, mode: CustomMode) -> Provider {
    let app = app.clone();
    Provider {
        timeout: TIMEOUT,
        ..Provider::new(Place::Local, move |request| format(&app, &mode, request))
    }
}

fn format(app: &AppHandle, mode: &CustomMode, request: &Request) -> Result<String> {
    let prompt = Prompt::new(mode, &request.transcript, &request.context);
    let texts = request.transcript.len() + request.context.quoted().len();
    let cancelled = || request.is_cancelled();
    with_helper(app, Slot::Formatting, Need::Take(&cancelled), |attempt| {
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

/// Applies the mode Clean with S1-mini, which it loads first if necessary.
pub fn cleaner(app: &AppHandle, clean: Clean) -> Provider {
    let app = app.clone();
    Provider {
        timeout: TIMEOUT,
        ..Provider::new(Place::Local, move |request| tidy(&app, &clean, request))
    }
}

fn tidy(app: &AppHandle, clean: &Clean, request: &Request) -> Result<String> {
    let cancelled = || request.is_cancelled();
    with_helper(app, Slot::Cleanup, Need::Take(&cancelled), |attempt| {
        let Attempt { helper, give_up } = attempt;
        cleanup::tidy(clean, &request.transcript, |message| {
            let budget = helper::budget(message.len());
            let messages = helper::messages(cleanup::TASK, Vec::new(), message);
            helper.generate(messages, budget, request.time_left(), give_up)
        })
    })
}

/// Loads the model at `path` and uses it from then on, in a worker. The previous model stays the choice
/// until that has worked, but leaves the memory first, because two can be too much for this Mac. A take
/// that uses the previous model finishes before that.
pub fn change(app: &AppHandle, slot: Slot, path: PathBuf, asker: Asker) {
    let app = app.clone();
    thread::spawn(move || {
        let model = slot.model(&app);
        let saved = with_helper(&app, slot, Need::New(&path, asker), |_| {
            // Before anyone else has a turn, who would load the previous model again.
            let saved = choose(&app, slot, &path);
            if saved.is_err() {
                model.unload();
            }
            Ok(saved)
        });
        if let Ok(Err(error)) = saved {
            let message = format!("RYM cannot remember this model: {error:#}.");
            model.current().failure = Some(library::Failure { path, message });
        }
        publish(&app);
    });
}

fn choose(app: &AppHandle, slot: Slot, path: &Path) -> Result<()> {
    library::remember(app, slot.purpose(), path)?;
    let path = Some(path.to_owned());
    app.state::<Store>().save(slot.settings(), &Saved { path })
}

/// See [`Purpose::remove`].
pub fn remove(
    app: &AppHandle,
    slot: Slot,
    path: &Path,
    delete: impl FnOnce(&[&Path]) -> Result<()>,
) -> Result<()> {
    let model = slot.model(app);
    // Nothing can start to load it while this has the lock.
    let mut current = model.settle();
    let chosen = saved(app, slot);
    let loaded = match &current.activity {
        Activity::Loaded(_, loaded) => Some(loaded.clone()),
        _ => None,
    };
    // The user can also have moved that file, which does not matter to a loaded model.
    let was_there = loaded.as_ref().is_some_and(|loaded| loaded.exists());
    let used = [&chosen, &loaded].into_iter().flatten();
    delete(&used.map(PathBuf::as_path).collect::<Vec<_>>())?;
    if loaded.is_some_and(|loaded| loaded == path || was_there && !loaded.exists()) {
        current.activity = Activity::Unloaded;
    }
    if chosen.as_deref() == Some(path) {
        app.state::<Store>()
            .save(slot.settings(), &Saved::default())?;
    }
    current.failure.take_if(|failure| failure.path == path);
    Ok(())
}

/// The turn of one thread with the loaded model.
struct Attempt<'a> {
    helper: &'a mut Helper,
    give_up: &'a dyn Fn() -> bool,
}

/// Who needs a model, and which one.
#[derive(Clone, Copy)]
enum Need<'a> {
    /// A take, until this says that nobody waits for it any more.
    Take(&'a dyn Fn() -> bool),
    /// One step of a summary.
    Summary {
        /// Nobody wants it any more.
        cancelled: &'a dyn Fn() -> bool,
        /// The user dictates, so it waits.
        dictates: &'a dyn Fn() -> bool,
    },
    /// Settings, the chosen model.
    Chosen,
    /// Settings, this model, which is loaded anew.
    New(&'a Path, Asker),
}

impl Need<'_> {
    fn is_cancelled(&self) -> bool {
        matches!(self, Need::Take(cancelled) | Need::Summary { cancelled, .. } if cancelled())
    }

    /// Whether it must leave the model to a take, or to the speech model for one.
    fn gives_way(&self, model: &LanguageModel) -> bool {
        let Need::Summary { dictates, .. } = self else {
            return false;
        };
        // Without the lock on the model.
        let dictates = dictates();
        dictates || model.current().takes > 0
    }
}

/// Gives `work` the model, which it loads if necessary. It waits for whoever has the model now, so do
/// not call it on the main thread. The error is fit for the user.
fn with_helper<T>(
    app: &AppHandle,
    slot: Slot,
    need: Need,
    work: impl FnOnce(Attempt) -> Result<T, Failure>,
) -> Result<T> {
    let model = slot.model(app);
    let unload = Arc::new(AtomicBool::new(false));
    let unloading = || unload.load(Ordering::Relaxed);
    let take = matches!(need, Need::Take(_));
    let cancelled = || need.is_cancelled() || model.current().quitting;
    let gives_way = || need.gives_way(model);
    let give_up = || cancelled() || gives_way();
    let (path, loaded) = {
        let mut current = model.turn(&need)?;
        // The choice can have changed during the wait.
        let chosen = saved(app, slot);
        let (path, anew) = match need {
            Need::New(path, asker) => {
                ensure!(asker.may_replace(chosen.as_deref(), path), STOPPED);
                (Some(path.to_owned()), true)
            }
            Need::Take(_) | Need::Summary { .. } | Need::Chosen => (chosen, false),
        };
        let path = path.context(slot.missing())?;
        let loaded = match std::mem::take(&mut current.activity) {
            // macOS can end the helper to get its memory back.
            Activity::Loaded(helper, loaded) if loaded == path && !anew => helper.if_running(),
            _ => None,
        };
        current.failure = None;
        current.activity = Activity::Busy {
            path: path.clone(),
            loading: loaded.is_none(),
            take,
            unload: unload.clone(),
        };
        (path, loaded)
    };
    publish(app);
    let stop_loading = || (!take && unloading()) || give_up();
    let (helper, result) = match loaded.map_or_else(|| load(slot, &path, stop_loading), Ok) {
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

    let loading_failed = helper.is_none();
    let gave_up = stop_loading();
    let out_of_memory = matches!(result, Err(Failure::Problem(Problem::OutOfMemory)));
    let mut current = model.current();
    // With the lock, so that no request to unload it gets lost.
    let helper = helper.filter(|_| !unloading() && !out_of_memory);
    current.activity = match helper.and_then(Helper::if_running) {
        Some(helper) => Activity::Loaded(helper, path.clone()),
        None => Activity::Unloaded,
    };
    if let (Err(failure), Activity::Unloaded, false) = (&result, &current.activity, gave_up) {
        current.failure = Some(library::Failure {
            message: explain(slot, failure, &path),
            path: path.clone(),
        });
    }
    drop(current);
    model.settled.notify_all();
    publish(app);
    result.map_err(|failure| {
        let message = explain(slot, &failure, &path);
        let unwanted = loading_failed && unloading();
        anyhow!(Explained {
            failure,
            message,
            unwanted
        })
    })
}

/// A failure with what to tell the user. Who asked can tell from it whether to try again.
#[derive(Debug)]
struct Explained {
    failure: Failure,
    message: String,
    /// The user stopped the loading in Settings.
    unwanted: bool,
}

impl fmt::Display for Explained {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Explained {}

fn load(slot: Slot, path: &Path, give_up: impl Fn() -> bool) -> Result<Helper, Failure> {
    // Each time, because another file can have taken its place.
    fit(slot, path)?;
    Helper::load(&program()?, path, give_up)
}

fn fit(slot: Slot, path: &Path) -> Result<(), Failure> {
    match library::fits(slot.purpose(), path) {
        Ok(true) => Ok(()),
        Ok(false) => Err(Failure::Misfit),
        Err(_) => Err(Failure::Problem(Problem::Unreadable)),
    }
}

/// Returns what to tell the user if the file cannot be a language model for this Mac.
pub fn check(slot: Slot, path: &Path) -> Result<(), String> {
    match fit(slot, path).and_then(|()| Helper::check(&program()?, path)) {
        // It says nothing about the file: this Mac is busy, perhaps because it loads the same one.
        Ok(()) | Err(Failure::TimedOut) => Ok(()),
        Err(failure) => Err(explain(slot, &failure, path)),
    }
}

fn program() -> Result<PathBuf, Failure> {
    process::program("rym-language-model").map_err(|_| Failure::Stopped)
}

const STOPPED: &str = "The language model was stopped.";

/// What to tell the user.
fn explain(slot: Slot, failure: &Failure, path: &Path) -> String {
    let gigabytes = |bytes: u64| format!("{:.1} GB", bytes as f64 / 1e9);
    let problem = match failure {
        Failure::TimedOut => return "The language model took too long.".into(),
        Failure::Stopped => return "The language model stopped unexpectedly.".into(),
        Failure::Misfit => {
            let reason = match slot {
                Slot::Formatting => "it is S1-mini, which works only in the mode Clean",
                Slot::Cleanup => "Clean works only with S1-mini from the model library",
            };
            return format!("RYM cannot use {}: {reason}.", name(path));
        }
        Failure::Problem(Problem::Unreadable) if slot == Slot::Cleanup && !path.exists() => {
            return slot.missing().into();
        }
        Failure::Problem(problem) => problem,
    };
    let reason = match problem {
        Problem::Cancelled => return STOPPED.into(),
        Problem::TooLong => return "The text is too long for the language model.".into(),
        Problem::Endless => return "The language model did not come to an end.".into(),
        Problem::Failed => return "The language model failed.".into(),
        Problem::OutOfMemory if slot == Slot::Cleanup => {
            return "S1-mini ran out of memory. Quit other apps, or unload the language model in \
                    Settings."
                .into();
        }
        Problem::OutOfMemory => {
            return "The language model ran out of memory. Quit other apps, or choose a smaller \
                    model."
                .into();
        }
        Problem::Unreadable if !path.exists() => "the file is missing".into(),
        Problem::Unreadable => "RYM is not allowed to read the file".into(),
        Problem::NotGguf => "the file is not a GGUF model".into(),
        Problem::Damaged => "the file is incomplete or damaged".into(),
        Problem::Unsupported(kind) => format!("RYM does not support models of the kind “{kind}”"),
        Problem::NotChat => "it is not a chat model that takes instructions".into(),
        Problem::TooLarge { needed, limit } => format!(
            "it needs about {} of memory, and {} has {} for models",
            gigabytes(*needed),
            computer!(),
            gigabytes(*limit)
        ),
    };
    format!("RYM cannot use {}: {reason}.", name(path))
}

/// The choice of the user.
pub fn saved(app: &AppHandle, slot: Slot) -> Option<PathBuf> {
    app.state::<Store>().load::<Saved>(slot.settings()).path
}

pub fn in_use(app: &AppHandle, slot: Slot) -> InUse {
    let model = slot.model(app);
    let current = model.current();
    InUse {
        model: saved(app, slot),
        memory: match &current.activity {
            Activity::Unloaded => Memory::Empty,
            Activity::Busy {
                path,
                loading: true,
                take,
                ..
            } => Memory::Loading {
                path: path.clone(),
                cancellable: !take,
            },
            Activity::Busy { path, .. } | Activity::Loaded(_, path) => Memory::Loaded(path.clone()),
        },
        failure: current.failure.clone(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;

    fn busy() -> Activity {
        Activity::Busy {
            path: PathBuf::new(),
            loading: false,
            take: false,
            unload: Arc::default(),
        }
    }

    #[test]
    fn clean_loads_no_other_model() {
        let path = std::env::temp_dir().join(format!("rym-slot-{}.gguf", std::process::id()));
        std::fs::write(&path, "GGUF").unwrap();
        let refused = load(Slot::Cleanup, &path, || false).err();
        let checked = check(Slot::Cleanup, &path);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(refused, Some(Failure::Misfit));
        let problem = "Clean works only with S1-mini from the model library.";
        assert!(checked.unwrap_err().ends_with(problem));

        let missing = check(Slot::Cleanup, &path).unwrap_err();
        assert!(missing.contains("S1-mini") && missing.contains("model library"));
    }

    /// See "Tests" in README.md.
    #[test]
    #[ignore = "needs a model"]
    fn s1_mini_loads_only_for_clean() {
        let model = std::env::var_os("RYM_CLEANUP_MODEL").map(PathBuf::from);
        let model = model.unwrap_or_else(|| {
            let home = std::env::home_dir().unwrap();
            home.join(".cache/rym-test-models/s1-mini-q4_k_m.gguf")
        });
        assert_eq!(fit(Slot::Cleanup, &model), Ok(()));
        let refused = load(Slot::Formatting, &model, || false).err();
        assert_eq!(refused, Some(Failure::Misfit));
        let problem = "it is S1-mini, which works only in the mode Clean.";
        assert!(
            check(Slot::Formatting, &model)
                .unwrap_err()
                .ends_with(problem)
        );
    }

    #[test]
    fn a_take_goes_before_a_summary_that_waited_longer() {
        let model = Arc::new(LanguageModel::default());
        model.current().activity = busy();
        let (sender, order) = channel();
        let start = |name: &'static str, take: bool| {
            let (model, sender) = (model.clone(), sender.clone());
            thread::spawn(move || {
                let no = &|| false;
                let need = if take {
                    Need::Take(no)
                } else {
                    Need::Summary {
                        cancelled: no,
                        dictates: no,
                    }
                };
                let turn = model.turn(&need).unwrap();
                sender.send((name, turn.takes)).unwrap();
            })
        };
        let summary = start("summary", false);
        thread::sleep(CHECK * 2);
        let take = start("take", true);
        // What a summary that writes now looks at.
        while model.current().takes == 0 {
            thread::yield_now();
        }
        model.current().activity = Activity::Unloaded;
        model.settled.notify_all();
        assert_eq!(order.recv().unwrap(), ("take", 0));
        assert_eq!(order.recv().unwrap(), ("summary", 0));
        summary.join().unwrap();
        take.join().unwrap();
    }

    #[test]
    fn a_summary_waits_for_a_dictation_that_needs_no_language_model() {
        let model = LanguageModel::default();
        let dictating = &AtomicBool::new(true);
        thread::scope(|scope| {
            let waits = scope.spawn(|| {
                let need = Need::Summary {
                    cancelled: &|| false,
                    dictates: &|| dictating.load(Ordering::Relaxed),
                };
                assert!(need.gives_way(&model));
                model.turn(&need).is_ok() && !need.gives_way(&model)
            });
            thread::sleep(CHECK * 2);
            let too_early = waits.is_finished();
            dictating.store(false, Ordering::Relaxed);
            assert!(!too_early && waits.join().unwrap());
        });
    }

    #[test]
    fn a_summary_that_waits_can_be_cancelled() {
        for dictates in [false, true] {
            let model = LanguageModel::default();
            if !dictates {
                model.current().activity = busy();
            }
            let cancelled = &AtomicBool::new(false);
            thread::scope(|scope| {
                let waits = scope.spawn(|| {
                    let need = Need::Summary {
                        cancelled: &|| cancelled.load(Ordering::Relaxed),
                        dictates: &|| dictates,
                    };
                    model.turn(&need).is_err()
                });
                thread::sleep(CHECK * 2);
                let too_early = waits.is_finished();
                cancelled.store(true, Ordering::Relaxed);
                assert!(!too_early && waits.join().unwrap());
            });
        }
    }
}
