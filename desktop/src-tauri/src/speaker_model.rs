//! Chooses the speaker model, and holds it in memory while something needs it.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;

use anyhow::{Result, anyhow};
use rym::speakers::Network;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::library::{self, Asker, Failure, InUse, Memory, Purpose, name, publish};
use crate::store::Store;

/// The name of the settings file.
const SETTINGS: &str = "speaker-model";

#[derive(Default)]
pub struct SpeakerModel {
    current: Mutex<Current>,
    /// Taken by whoever loads or removes a model, which waits. Taken before `current`.
    turn: Mutex<()>,
}

#[derive(Default)]
struct Current {
    /// An analysis that runs keeps it, also after Unload.
    loaded: Option<(PathBuf, Arc<Network>)>,
    loading: Option<PathBuf>,
    /// Why the last attempt to load a model failed, for Settings.
    failure: Option<Failure>,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    path: Option<PathBuf>,
}

impl SpeakerModel {
    fn current(&self) -> MutexGuard<'_, Current> {
        self.current.lock().unwrap()
    }
}

/// Loads the model at `path` and uses it from then on, in a worker. The previous model stays the choice
/// until that has worked.
pub fn change(app: &AppHandle, path: PathBuf, asker: Asker) {
    let app = app.clone();
    thread::spawn(move || {
        let model = app.state::<SpeakerModel>();
        let _turn = model.turn.lock().unwrap();
        if asker.may_replace(saved(&app).as_deref(), &path) && load(&app, &path) {
            if let Err(error) = choose(&app, &path) {
                let message = format!("RYM cannot remember this model: {error:#}.");
                let mut current = model.current();
                current.loaded = None;
                current.failure = Some(Failure { path, message });
            }
            publish(&app);
        }
    });
}

/// Loads the chosen model, in a worker.
pub fn load_now(app: &AppHandle) {
    let app = app.clone();
    thread::spawn(move || {
        let model = app.state::<SpeakerModel>();
        let _turn = model.turn.lock().unwrap();
        if let Some(path) = saved(&app) {
            load(&app, &path);
        }
    });
}

/// Whoever calls this has the turn. Returns whether it worked.
fn load(app: &AppHandle, path: &Path) -> bool {
    let model = app.state::<SpeakerModel>();
    model.current().loading = Some(path.into());
    publish(app);
    let loaded = Network::load(path);
    let mut current = model.current();
    current.loading = None;
    current.failure = None;
    let worked = loaded.is_ok();
    match loaded {
        Ok(network) => current.loaded = Some((path.into(), Arc::new(network))),
        Err(error) => {
            let message = explain(path, &error);
            let path = path.into();
            current.failure = Some(Failure { path, message });
        }
    }
    drop(current);
    publish(app);
    worked
}

/// Runs `work` with the chosen model, and loads it before if necessary, only for that. `None` if the
/// user has not chosen one.
pub fn with_network<T>(
    app: &AppHandle,
    work: impl FnOnce(&Network) -> Result<T>,
) -> Option<Result<T>> {
    let model = app.state::<SpeakerModel>();
    let turn = model.turn.lock().unwrap();
    let path = saved(app)?;
    let loaded = || {
        let current = model.current();
        let loaded = current.loaded.as_ref();
        loaded.and_then(|(loaded, network)| (*loaded == path).then(|| network.clone()))
    };
    let already = loaded();
    let is_mine = already.is_none() && load(app, &path);
    let network = already.or_else(loaded);
    drop(turn);
    let Some(network) = network else {
        let failure = model.current().failure.clone();
        let why = failure.map_or("RYM cannot load the speaker model".into(), |failure| {
            failure.message.trim_end_matches('.').to_owned()
        });
        return Some(Err(anyhow!(why)));
    };
    let result = work(&network);
    // The user can have chosen another one meanwhile.
    let is_same = |(_, loaded): &mut (_, Arc<Network>)| Arc::ptr_eq(loaded, &network);
    if is_mine && model.current().loaded.take_if(is_same).is_some() {
        publish(app);
    }
    Some(result)
}

pub fn unload(app: &AppHandle) {
    app.state::<SpeakerModel>().current().loaded = None;
    publish(app);
}

fn choose(app: &AppHandle, path: &Path) -> Result<()> {
    library::remember(app, Purpose::Speakers, path)?;
    let path = Some(path.to_owned());
    app.state::<Store>().save(SETTINGS, &Saved { path })
}

/// See [`Purpose::remove`].
pub fn remove(
    app: &AppHandle,
    path: &Path,
    delete: impl FnOnce(&[&Path]) -> Result<()>,
) -> Result<()> {
    let model = app.state::<SpeakerModel>();
    let _turn = model.turn.lock().unwrap();
    let chosen = saved(app);
    let mut current = model.current();
    let loaded = current.loaded.as_ref().map(|(path, _)| path.clone());
    let used = [&chosen, &loaded].into_iter().flatten();
    delete(&used.map(PathBuf::as_path).collect::<Vec<_>>())?;
    if loaded.is_some_and(|loaded| loaded == path || !loaded.exists()) {
        current.loaded = None;
    }
    if chosen.as_deref() == Some(path) {
        app.state::<Store>().save(SETTINGS, &Saved::default())?;
    }
    current.failure.take_if(|failure| failure.path == path);
    Ok(())
}

/// Returns what to tell the user if the file cannot be a speaker model.
pub fn check(path: &Path) -> Result<(), String> {
    let network = Network::load(path);
    network.map(drop).map_err(|error| explain(path, &error))
}

fn explain(path: &Path, error: &anyhow::Error) -> String {
    format!("RYM cannot use {}: {error}.", name(path))
}

/// The choice of the user.
pub fn saved(app: &AppHandle) -> Option<PathBuf> {
    app.state::<Store>().load::<Saved>(SETTINGS).path
}

pub fn in_use(app: &AppHandle) -> InUse {
    let model = app.state::<SpeakerModel>();
    let current = model.current();
    let loaded = current.loaded.as_ref();
    let loading = |path: &PathBuf| Memory::Loading {
        path: path.clone(),
        cancellable: false,
    };
    InUse {
        model: saved(app),
        memory: match &current.loading {
            Some(path) => loading(path),
            None => loaded.map_or(Memory::Empty, |(path, _)| Memory::Loaded(path.clone())),
        },
        failure: current.failure.clone(),
    }
}
