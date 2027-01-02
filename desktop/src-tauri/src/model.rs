//! Loads the speech model, and transcribes with it. The library has the files.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError, TryLockError};
use std::thread;
use std::time::Duration;

use anyhow::{Error, Result, anyhow, ensure};
use rym::audio::Clip;
use rym::transcribe::{self, Language};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::dictation;
use crate::library::{self, Asker, Failure, InUse, Memory, Purpose, name, publish};
use crate::speech::{self, Speech};
use crate::store::Store;
use crate::{preview, process};

/// The name of the settings file.
const SETTINGS: &str = "model";

#[derive(Default)]
pub struct Model {
    state: Mutex<Current>,
    /// Signals the end of `Activity::Loading` and `Activity::Unloading`.
    settled: Condvar,
    transcriber: Mutex<Option<Speech>>,
    /// How many wait for `transcriber`, without previews.
    waiting: AtomicUsize,
}

#[derive(Default)]
struct Current {
    activity: Activity,
    /// The model for the next take. Once there is one, there is always one.
    path: Option<PathBuf>,
    /// Whether that model is in `Model::transcriber`. Changes only at the end of an activity.
    loaded: bool,
    failure: Option<Failure>,
}

#[derive(Default)]
enum Activity {
    #[default]
    Idle,
    /// Must end before the app may exit.
    Loading(PathBuf),
    /// Waits for the take that is being transcribed.
    Unloading,
    /// The app is exiting, so nothing may start.
    Quitting,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    /// `None` is the default model.
    path: Option<PathBuf>,
}

/// Keeps previews away from the model.
struct Waiting<'a>(&'a AtomicUsize);

impl<'a> Waiting<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::Relaxed);
        Self(count)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Model {
    fn current(&self) -> MutexGuard<'_, Current> {
        self.state.lock().unwrap()
    }

    /// Waits until no model is loading, then releases the model before the app exits.
    pub fn release(&self) {
        self.settle().activity = Activity::Quitting;
        self.replace(None, || ());
    }

    /// Waits until no thread loads or unloads a model.
    fn settle(&self) -> MutexGuard<'_, Current> {
        self.settled
            .wait_while(self.current(), |current| {
                matches!(current.activity, Activity::Loading(_) | Activity::Unloading)
            })
            .unwrap()
    }

    /// Waits for the take that is being transcribed. Nobody uses a model during `meanwhile`.
    fn replace(&self, new: Option<Speech>, meanwhile: impl FnOnce()) {
        let mut transcriber = self.transcriber();
        meanwhile();
        let old = std::mem::replace(&mut *transcriber, new);
        drop(transcriber);
        drop(old);
    }

    fn transcriber(&self) -> MutexGuard<'_, Option<Speech>> {
        let _waiting = Waiting::new(&self.waiting);
        // A panic in an earlier take does not make the model unusable.
        let transcriber = self.transcriber.lock();
        transcriber.unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `ask` with the model, but only while nobody else waits for it. Starts again if a take, an
    /// unload or a new model came in between: then the second argument of `ask` returns true, and `ask`
    /// must return soon. Returns `None` if no model is loaded or `ended` returns true.
    pub fn preview<T>(
        &self,
        ended: &dyn Fn() -> bool,
        mut ask: impl FnMut(&mut Speech, &dyn Fn() -> bool) -> T,
    ) -> Option<T> {
        while !ended() {
            let gave_way = Cell::new(false);
            let stop = || {
                gave_way.set(gave_way.get() || self.waiting.load(Ordering::Relaxed) > 0);
                gave_way.get() || ended()
            };
            // It never waits in the queue for the lock, where it could come before a take.
            if !stop()
                && let Some(mut transcriber) = self.try_lock()
            {
                let answer = ask(transcriber.as_mut()?, &stop);
                if !gave_way.get() {
                    return Some(answer);
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        None
    }

    fn try_lock(&self) -> Option<MutexGuard<'_, Option<Speech>>> {
        match self.transcriber.try_lock() {
            Ok(transcriber) => Some(transcriber),
            Err(TryLockError::Poisoned(error)) => Some(error.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.current().loaded
    }

    /// Changes the model that is loaded, if there is one. Waits for the take that is being transcribed.
    pub fn adjust(&self, change: impl FnOnce(&mut Speech)) {
        if let Some(transcriber) = &mut *self.transcriber() {
            change(transcriber);
        }
    }
}

/// Transcribes with the model that is in use at that time, and loads it first if necessary. Also returns
/// the language of that model, because the user can change to another one right after this.
pub fn transcribe(app: &AppHandle, clip: &Clip) -> Result<(String, Language)> {
    let model = app.state::<Model>();
    // Also while the model loads, so that this take comes before the preview tries it out.
    let _waiting = Waiting::new(&model.waiting);
    loop {
        if let Some(transcriber) = &mut *model.transcriber() {
            return Ok((transcriber.transcribe(clip)?, transcriber.language()));
        }
        if !open(app)? {
            let current = model.current();
            let failure = current.failure.as_ref();
            let message = failure.map(|failure| failure.message.clone());
            return Err(message.map_or_else(|| anyhow!("no speech model is loaded"), Error::msg));
        }
    }
}

/// Makes sure that a model is loaded: the one in use, the chosen one, or else the default. Returns
/// false if there is none. It waits, so do not call it on the main thread.
pub fn open(app: &AppHandle) -> Result<bool> {
    let model = app.state::<Model>();
    let default = transcribe::default_model()?;
    let chosen = {
        let mut current = model.settle();
        if current.loaded {
            return Ok(true);
        }
        if let Activity::Quitting = current.activity {
            return Ok(false);
        }
        let used = current.path.clone().or_else(|| saved(app));
        let chosen = used.unwrap_or_else(|| default.clone());
        if chosen == default && !default.is_file() {
            return Ok(false);
        }
        current.activity = Activity::Loading(chosen.clone());
        chosen
    };
    publish(app);
    let mut opened = load(app, &chosen);
    let mut path = chosen.clone();
    let mut message = opened.as_ref().err().cloned();
    if opened.is_err() && chosen != default && default.is_file() {
        opened = load(app, &default);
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

/// Loads the model in use again, in a worker.
pub fn load_now(app: &AppHandle) {
    let app = app.clone();
    thread::spawn(move || {
        if let Err(error) = open(&app) {
            eprintln!("{error:#}");
        }
    });
}

/// Changes to the model at `path`, in a worker.
pub fn change(app: &AppHandle, path: PathBuf, asker: Asker) {
    let app = app.clone();
    thread::spawn(move || {
        {
            let model = app.state::<Model>();
            let mut current = model.settle();
            if let Activity::Quitting = current.activity {
                return;
            }
            if !asker.may_replace(current.path.as_deref(), &path) {
                return;
            }
            current.failure = None;
            current.activity = Activity::Loading(path.clone());
        }
        publish(&app);
        adopt(&app, path);
    });
}

/// Frees the memory in a worker, after the take that is being transcribed. The next take loads the
/// model again.
pub fn unload(app: &AppHandle) {
    let app = app.clone();
    thread::spawn(move || {
        let model = app.state::<Model>();
        {
            let mut current = model.settle();
            if !current.loaded || matches!(current.activity, Activity::Quitting) {
                return;
            }
            current.activity = Activity::Unloading;
        }
        model.replace(None, || ());
        let mut current = model.current();
        current.activity = Activity::Idle;
        current.loaded = false;
        drop(current);
        model.settled.notify_all();
        publish(&app);
    });
}

/// Loads the model at `path` and uses it from then on. The previous model stays in use and stays
/// the choice until that has worked. Call it during `Activity::Loading`.
fn adopt(app: &AppHandle, path: PathBuf) {
    let (new, message) = match load(app, &path) {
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
fn finish(app: &AppHandle, new: Option<(Speech, PathBuf)>, failure: Option<Failure>) -> bool {
    let model = app.state::<Model>();
    let path = new.map(|(transcriber, path)| {
        model.replace(Some(transcriber), || preview::forget_speed(app));
        path
    });
    let mut current = model.current();
    current.activity = Activity::Idle;
    current.loaded |= path.is_some();
    current.path = path.or(current.path.take());
    current.failure = failure;
    let loaded = current.loaded;
    drop(current);
    model.settled.notify_all();
    publish(app);
    preview::prepare(app);
    loaded
}

/// Returns what to tell the user if it fails.
fn load(app: &AppHandle, path: &Path) -> Result<Speech, String> {
    let loaded = (|| {
        ensure!(path.exists(), "the file is missing");
        let helper = process::program("rym-speech-model")?;
        Speech::load(&helper, path, library::language(app, path))
    })();
    loaded.map_err(|error| {
        eprintln!("{error:#}");
        explain(path, &error)
    })
}

/// Returns what to tell the user if the file cannot be a speech model.
pub fn check(path: &Path) -> Result<(), String> {
    speech::check(path).map_err(|error| explain(path, &error))
}

fn explain(path: &Path, error: &Error) -> String {
    // The first cause, because the message on top repeats the path.
    let mut causes = error.chain();
    let cause = causes.nth(1).unwrap_or(error.root_cause());
    format!("RYM cannot use {}: {cause}.", name(path))
}

pub fn in_use(app: &AppHandle) -> InUse {
    let model = app.state::<Model>();
    let current = model.current();
    let loaded = || current.path.clone().filter(|_| current.loaded);
    InUse {
        model: current.path.clone(),
        memory: match &current.activity {
            Activity::Loading(path) => Memory::Loading {
                path: path.clone(),
                cancellable: false,
            },
            _ => loaded().map_or(Memory::Empty, Memory::Loaded),
        },
        failure: current.failure.clone(),
    }
}

/// The choice of the user, or `None` for the default model.
pub fn saved(app: &AppHandle) -> Option<PathBuf> {
    app.state::<Store>().load::<Saved>(SETTINGS).path
}

fn choose(app: &AppHandle, path: &Path) -> Result<()> {
    library::remember(app, Purpose::Speech, path)?;
    let path = (path != transcribe::default_model()?).then(|| path.to_owned());
    app.state::<Store>().save(SETTINGS, &Saved { path })
}

/// See [`Purpose::remove`].
pub fn remove(
    app: &AppHandle,
    path: &Path,
    delete: impl FnOnce(&[&Path]) -> Result<()>,
) -> Result<()> {
    let model = app.state::<Model>();
    // Nothing can start to load it while this has the lock.
    let mut current = model.settle();
    delete(current.path.as_deref().as_slice())?;
    if saved(app).as_deref() == Some(path) {
        app.state::<Store>().save(SETTINGS, &Saved::default())?;
    }
    current.failure.take_if(|failure| failure.path == path);
    Ok(())
}
