//! The library of models in Settings: what is on this Mac, what is in memory, and what RYM can download.
//!
//! A model has a [`Purpose`]. The code that runs the models of a purpose has them in memory and
//! remembers which one the user chose. This module knows the files: a model is either in the
//! catalog, so RYM downloads it and may delete it, or a file of the user, which RYM only refers to.
//!
//! To add a purpose, add it to [`Purpose`], answer the `match`es below, and give it an [`Entry`] in the
//! catalog. In Settings it needs a heading in `ModelsSection.tsx`. A feature that needs a model shows
//! `RequiredModel` from there.

mod files;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Result, ensure};
use rym::mode::ModelChoice;
use rym::transcribe::Language;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use crate::dictation::Dictation;
use crate::download::{self, Cancel, Download};
use crate::language_model::{self, Slot};
use crate::modes::{self, Modes};
use crate::store::Store;
use crate::tray::{self, SpeechMenu};
use crate::{model, speaker_model};
use files::{CATALOG, Entry, Files, Rating};

/// The name of the settings file, and of the event with all [`Group`]s for every window.
const NAME: &str = "models";

/// What a model is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Purpose {
    /// Turns speech into text.
    Speech,
    /// Rewrites the text of a mode of the user, and writes summaries.
    Formatting,
    /// Tidies the text of the mode Clean.
    Cleanup,
    /// Finds out who speaks when in a meeting.
    Speakers,
}

/// How a purpose uses its models now.
pub struct InUse {
    /// Who needs a model gets this one, whether or not it is in memory yet.
    pub model: Option<PathBuf>,
    pub memory: Memory,
    pub failure: Option<Failure>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Memory {
    Empty,
    Loading {
        path: PathBuf,
        /// Unloading ends it. Otherwise something waits for the model.
        cancellable: bool,
    },
    Loaded(PathBuf),
}

/// Why the last attempt to load or use a model failed.
#[derive(Clone)]
pub struct Failure {
    pub path: PathBuf,
    pub message: String,
}

/// Who asks for another model.
#[derive(Clone, Copy)]
pub enum Asker {
    User,
    /// A download that is complete.
    Download,
}

impl Asker {
    /// A download is used only if there is no model in use, or if it replaces its file.
    pub fn may_replace(self, used: Option<&Path>, new: &Path) -> bool {
        match self {
            Self::User => true,
            Self::Download => used.is_none_or(|used| used == new || !used.exists()),
        }
    }
}

impl Purpose {
    const ALL: [Self; 4] = [
        Self::Speech,
        Self::Formatting,
        Self::Cleanup,
        Self::Speakers,
    ];

    fn in_use(self, app: &AppHandle) -> InUse {
        match self {
            Self::Speech => model::in_use(app),
            Self::Formatting => language_model::in_use(app, Slot::Formatting),
            Self::Cleanup => language_model::in_use(app, Slot::Cleanup),
            Self::Speakers => speaker_model::in_use(app),
        }
    }

    /// The path in the settings, which can differ from the model in use if that file is gone.
    fn saved(self, app: &AppHandle) -> Option<PathBuf> {
        match self {
            Self::Speech => model::saved(app),
            Self::Formatting => language_model::saved(app, Slot::Formatting),
            Self::Cleanup => language_model::saved(app, Slot::Cleanup),
            Self::Speakers => speaker_model::saved(app),
        }
    }

    /// Loads the model and uses it from then on. Until that has worked, the previous one stays the
    /// choice. A dictation that already needs the previous one gets it. Does not wait.
    fn switch(self, app: &AppHandle, path: PathBuf, asker: Asker) {
        match self {
            Self::Speech => model::change(app, path, asker),
            Self::Formatting => language_model::change(app, Slot::Formatting, path, asker),
            Self::Cleanup => language_model::change(app, Slot::Cleanup, path, asker),
            Self::Speakers => speaker_model::change(app, path, asker),
        }
    }

    fn load(self, app: &AppHandle) {
        match self {
            Self::Speech => model::load_now(app),
            Self::Formatting => language_model::load_now(app, Slot::Formatting),
            Self::Cleanup => language_model::load_now(app, Slot::Cleanup),
            Self::Speakers => speaker_model::load_now(app),
        }
    }

    /// Frees the memory, after the dictation that uses it. The next one loads the model again.
    fn unload(self, app: &AppHandle) {
        match self {
            Self::Speech => model::unload(app),
            Self::Formatting => language_model::unload(app, Slot::Formatting),
            Self::Cleanup => language_model::unload(app, Slot::Cleanup),
            Self::Speakers => speaker_model::unload(app),
        }
    }

    /// Has `delete` take the file away and forgets the model, while nothing can start to use it. If
    /// `delete` fails, nothing changes. It gets the paths in use. Waits.
    fn remove(
        self,
        app: &AppHandle,
        path: &Path,
        delete: impl FnOnce(&[&Path]) -> Result<()>,
    ) -> Result<()> {
        match self {
            Self::Speech => model::remove(app, path, delete),
            Self::Formatting => language_model::remove(app, Slot::Formatting, path, delete),
            Self::Cleanup => language_model::remove(app, Slot::Cleanup, path, delete),
            Self::Speakers => speaker_model::remove(app, path, delete),
        }
    }

    /// Says why the file cannot be used, as far as its header shows.
    fn check(self, path: &Path) -> Result<(), String> {
        match self {
            Self::Speech => model::check(path),
            Self::Formatting => language_model::check(Slot::Formatting, path),
            Self::Cleanup => language_model::check(Slot::Cleanup, path),
            Self::Speakers => speaker_model::check(path),
        }
    }

    /// Whether RYM always needs a model for this, so that the one in use cannot be removed.
    fn is_vital(self) -> bool {
        match self {
            Self::Speech => true,
            Self::Formatting | Self::Cleanup | Self::Speakers => false,
        }
    }

    /// The modes that stop working without a model of this purpose.
    fn modes(self, app: &AppHandle) -> Vec<String> {
        match self {
            // The last one cannot be removed.
            Self::Speech => Vec::new(),
            // A meeting keeps its transcript without one.
            Self::Speakers => Vec::new(),
            Self::Cleanup => vec![modes::CLEAN_NAME.into()],
            Self::Formatting => {
                let modes = app.state::<Modes>();
                let modes = modes.current();
                let local = modes.custom.iter();
                let local = local.filter(|mode| mode.model == ModelChoice::Local);
                local.map(|mode| mode.name.clone()).collect()
            }
        }
    }

    /// The name and the extensions of the files for the Open dialog.
    fn kind(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::Speech => ("whisper.cpp or GGUF model", &["bin", "gguf"]),
            Self::Formatting | Self::Cleanup | Self::Speakers => ("GGUF model", &["gguf"]),
        }
    }
}

pub struct Library {
    files: Files,
    downloads: Mutex<Downloads>,
    checked: Mutex<HashMap<PathBuf, Checked>>,
    /// Taken for each change of [`Saved`].
    saving: Mutex<()>,
}

/// By the path that the download goes to.
#[derive(Default)]
struct Downloads {
    running: HashMap<PathBuf, Running>,
    failures: HashMap<PathBuf, String>,
    /// The app is exiting, so nothing may start.
    quitting: bool,
}

struct Running {
    received: u64,
    cancel: Cancel,
}

/// The result of [`Purpose::check`] for the file as it was then.
struct Checked {
    stamp: Stamp,
    problem: Option<String>,
}

type Stamp = (u64, SystemTime);

/// The files of the user that worked once. RYM only refers to them.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    files: Vec<OwnFile>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct OwnFile {
    purpose: Purpose,
    path: PathBuf,
}

/// The models of one purpose.
#[derive(Clone, Serialize)]
pub struct Group {
    purpose: Purpose,
    models: Vec<ModelView>,
    /// Loading, so nothing else can load.
    busy: bool,
    /// About a file that is not one of the models, because it does not work.
    failure: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ModelView {
    /// Identifies it within its purpose.
    path: PathBuf,
    title: String,
    /// `None` for the user's own file.
    maker: Option<&'static str>,
    /// The code of the only language that it is for, such as `en`.
    only_language: Option<&'static str>,
    rating: Option<Rating>,
    note: Option<&'static str>,
    /// Where it is, or will be.
    place: String,
    /// In bytes, of the file or of the download.
    size: Option<u64>,
    source: Source,
    installed: bool,
    /// It is there, and nothing in it says that it cannot work.
    usable: bool,
    usage: Usage,
    /// It loads, and Unload ends that.
    cancellable: bool,
    download: Option<Offer>,
    /// The bytes so far of a download that runs.
    received: Option<u64>,
    removal: Option<Removal>,
    /// Whether RYM knows if the file works.
    checked: bool,
    problem: Option<String>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
enum Source {
    /// RYM downloaded it, or offers to.
    Download,
    /// The user's own file.
    File,
}

/// Where a download comes from.
#[derive(Clone, Copy, Serialize)]
struct Offer {
    page: &'static str,
    size: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Usage {
    Unused,
    /// RYM loads it when it is needed.
    Chosen,
    Loading,
    Loaded,
}

/// What Remove does.
#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Removal {
    Delete,
    Forget,
}

impl Removal {
    /// Whether it takes the model at `used` away. That can be a link to the file that RYM deletes.
    fn affects(self, path: &Path, used: &Path) -> bool {
        let target = |path: &Path| path.canonicalize().ok();
        let same_file = || target(path).is_some_and(|path| target(used) == Some(path));
        path == used || self == Self::Delete && same_file()
    }
}

impl Library {
    pub fn new(folder: PathBuf) -> Self {
        let files = Files::new(folder, CATALOG);
        files.clean_up();
        Self {
            files,
            downloads: Mutex::default(),
            checked: Mutex::default(),
            saving: Mutex::default(),
        }
    }

    fn downloads(&self) -> MutexGuard<'_, Downloads> {
        self.downloads.lock().unwrap()
    }

    /// Ends the downloads before the app exits.
    pub fn release(&self) {
        let mut downloads = self.downloads();
        downloads.quitting = true;
        for running in downloads.running.values() {
            running.cancel.cancel();
        }
    }

    /// The problem with this file, or `None` if it has not been checked since it changed.
    fn problem(&self, path: &Path) -> Option<Option<String>> {
        let checked = self.checked.lock().unwrap();
        let checked = checked.get(path)?;
        (Some(checked.stamp) == stamp(path)).then(|| checked.problem.clone())
    }
}

fn stamp(path: &Path) -> Option<Stamp> {
    let file = path.metadata().ok().filter(|file| file.is_file())?;
    Some((file.len(), file.modified().ok()?))
}

/// The files of the user for this purpose. One that was chosen before RYM had a library is only in the
/// settings of its purpose.
fn own_files(app: &AppHandle, purpose: Purpose) -> Vec<PathBuf> {
    let Saved { files } = app.state::<Store>().load(NAME);
    let files = files.into_iter().filter(|file| file.purpose == purpose);
    let mut paths: Vec<_> = files.map(|file| file.path).collect();
    if let Some(saved) = purpose.saved(app)
        && !paths.contains(&saved)
    {
        paths.push(saved);
    }
    let library = app.state::<Library>();
    paths.retain(|path| library.files.entry(path).is_none());
    paths
}

/// Keeps the model that was chosen until now in the list, and adds the new one. Call it before the new
/// choice is saved.
pub fn remember(app: &AppHandle, purpose: Purpose, new: &Path) -> Result<()> {
    change_own_files(app, purpose, |files| {
        if !files.iter().any(|file| file == new) {
            files.push(new.into());
        }
    })
}

fn change_own_files(
    app: &AppHandle,
    purpose: Purpose,
    change: impl FnOnce(&mut Vec<PathBuf>),
) -> Result<()> {
    let library = app.state::<Library>();
    let store = app.state::<Store>();
    let _saving = library.saving.lock().unwrap();
    let mut paths = own_files(app, purpose);
    change(&mut paths);
    paths.retain(|path| library.files.entry(path).is_none());
    let mut saved: Saved = store.load(NAME);
    let before = saved.files.clone();
    saved.files.retain(|file| file.purpose != purpose);
    let new = paths.into_iter().map(|path| OwnFile { purpose, path });
    saved.files.extend(new);
    saved.files.sort_by_key(|file| file.purpose);
    if saved.files != before {
        store.save(NAME, &saved)?;
    }
    Ok(())
}

#[tauri::command]
pub fn models(app: AppHandle) -> Vec<Group> {
    check_files(&app);
    view(&app)
}

/// Asks for a file, and uses that model if it works.
#[tauri::command]
pub fn choose_model(window: WebviewWindow, purpose: Purpose) {
    let app = window.app_handle().clone();
    let (name, extensions) = purpose.kind();
    app.dialog()
        .file()
        .set_parent(&window)
        .add_filter(name, extensions)
        .pick_file(move |file| {
            if let Some(path) = file.and_then(|file| file.into_path().ok()) {
                purpose.switch(&app, path, Asker::User);
            }
        });
}

#[tauri::command]
pub fn use_model(app: AppHandle, purpose: Purpose, path: PathBuf) {
    if find(&app, purpose, &path).is_some() {
        purpose.switch(&app, path, Asker::User);
    }
}

/// The choice in the menu bar.
pub fn use_speech_model(app: &AppHandle, path: &Path) {
    let model = find(app, Purpose::Speech, path);
    if model.is_some_and(|model| model.usage == Usage::Unused) {
        Purpose::Speech.switch(app, path.into(), Asker::User);
    }
    publish(app);
}

#[tauri::command]
pub fn load_model(app: AppHandle, purpose: Purpose) {
    purpose.load(&app);
}

#[tauri::command]
pub fn unload_model(app: AppHandle, purpose: Purpose) {
    purpose.unload(&app);
}

/// Downloads a model of the catalog. See [`Asker::may_replace`] for whether RYM then uses it.
#[tauri::command]
pub fn download_model(app: AppHandle, path: PathBuf) {
    thread::spawn(move || {
        let library = app.state::<Library>();
        let Some(entry) = library.files.entry(&path) else {
            return;
        };
        let download = {
            let mut downloads = library.downloads();
            if downloads.quitting || downloads.running.contains_key(&path) {
                return;
            }
            downloads.failures.remove(&path);
            Download::start(entry.remote).map(|(download, cancel)| {
                let received = 0;
                let running = Running { received, cancel };
                downloads.running.insert(path.clone(), running);
                download
            })
        };
        publish(&app);
        let mut published = Instant::now();
        let saved = download.and_then(|download| {
            download.save(&path, |bytes| {
                if let Some(running) = library.downloads().running.get_mut(&path) {
                    running.received = bytes;
                }
                if published.elapsed() > Duration::from_millis(100) {
                    published = Instant::now();
                    publish(&app);
                }
            })
        });
        let mut downloads = library.downloads();
        downloads.running.remove(&path);
        if let Err(error) = &saved {
            let message = format!("The download failed: {error:#}.");
            downloads.failures.insert(path.clone(), message);
        }
        let quitting = downloads.quitting;
        drop(downloads);
        publish(&app);
        if quitting || !matches!(saved, Ok(true)) {
            return;
        }
        entry.purpose.switch(&app, path, Asker::Download);
        check_files(&app);
    });
}

#[tauri::command]
pub fn cancel_download(app: AppHandle, path: PathBuf) {
    if let Some(running) = app.state::<Library>().downloads().running.get(&path) {
        running.cancel.cancel();
    }
}

/// Removes a model, if the user confirms it. Fails if something needs it now.
#[tauri::command]
pub fn remove_model(window: WebviewWindow, purpose: Purpose, path: PathBuf) -> Result<(), String> {
    let app = window.app_handle().clone();
    let Some(model) = find(&app, purpose, &path) else {
        return Ok(());
    };
    let Some(removal) = model.removal else {
        return Ok(());
    };
    let chosen = purpose.in_use(&app).model;
    let used = model.usage != Usage::Unused
        || chosen.is_some_and(|chosen| removal.affects(&path, &chosen));
    ensure_removable(&app, purpose, used).map_err(|error| error.to_string())?;
    let mut message = match removal {
        Removal::Delete => format!(
            "RYM deletes {}, which frees {}. You can download it again.",
            model.place,
            download::size(model.size.unwrap_or_default())
        ),
        Removal::Forget if model.installed => {
            format!("RYM only forgets it. The file stays at {}.", model.place)
        }
        Removal::Forget => "RYM forgets it. The file is already gone.".into(),
    };
    let modes = purpose.modes(&app);
    if used && !modes.is_empty() {
        let (noun, verb) = match modes.len() {
            1 => ("The mode", "needs"),
            _ => ("These modes", "need"),
        };
        message.push_str(&format!(
            "\n\n{noun} {verb} it, and will paste nothing until you choose or download a model: {}.",
            modes.join(", ")
        ));
    }
    app.dialog()
        .message(message)
        .title(format!("Remove {}?", model.title))
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Remove".into(),
            "Cancel".into(),
        ))
        .parent(&window)
        .show(move |confirmed| {
            if confirmed {
                thread::spawn(move || {
                    if let Err(error) = remove(&app, purpose, &path, removal) {
                        let mut dialog = app
                            .dialog()
                            .message(format!("{error:#}"))
                            .title("RYM could not remove the model")
                            .kind(MessageDialogKind::Error);
                        if let Some(settings) = app.get_webview_window("settings") {
                            dialog = dialog.parent(&settings);
                        }
                        dialog.show(|_| {});
                    }
                    publish(&app);
                });
            }
        });
    Ok(())
}

/// Does what the user confirmed, and no more.
fn remove(app: &AppHandle, purpose: Purpose, path: &Path, removal: Removal) -> Result<()> {
    let library = app.state::<Library>();
    let entry = library.files.entry(path);
    let download = entry.filter(|_| removal == Removal::Delete);
    let download = download.map(|entry| library.files.verify(entry));
    let download = download.transpose()?;
    purpose.remove(app, path, |used| {
        let used = used.iter().any(|used| removal.affects(path, used));
        ensure_removable(app, purpose, used)?;
        download.map_or(Ok(()), |download| library.files.delete(download))
    })?;
    if entry.is_none() {
        change_own_files(app, purpose, |files| files.retain(|file| file != path))?;
    }
    library.downloads().failures.remove(path);
    Ok(())
}

/// A dictation that already started keeps its model, and dictation always has one for speech.
fn ensure_removable(app: &AppHandle, purpose: Purpose, used: bool) -> Result<()> {
    if !used {
        return Ok(());
    }
    ensure!(
        !purpose.is_vital(),
        "Dictation needs this model. Use another speech model before you remove this one."
    );
    ensure!(
        !app.state::<Dictation>().has_takes(),
        "A dictation can need this model. Remove it when the dictation has ended."
    );
    Ok(())
}

fn find(app: &AppHandle, purpose: Purpose, path: &Path) -> Option<ModelView> {
    let models = group(app, purpose).models;
    models.into_iter().find(|model| model.path == path)
}

fn view(app: &AppHandle) -> Vec<Group> {
    Purpose::ALL.map(|purpose| group(app, purpose)).into()
}

fn group(app: &AppHandle, purpose: Purpose) -> Group {
    let library = app.state::<Library>();
    let in_use = purpose.in_use(app);
    let entries = library.files.entries(purpose);
    let downloads = entries.map(|entry| (library.files.path(entry), Some(entry)));
    let own = own_files(app, purpose).into_iter().map(|path| (path, None));
    let models: Vec<_> = downloads
        .chain(own)
        .map(|(path, entry)| describe(&library, purpose, &in_use, path, entry))
        .collect();
    let failure = in_use.failure;
    let failure = failure.filter(|failure| models.iter().all(|model| model.path != failure.path));
    Group {
        purpose,
        models,
        busy: matches!(in_use.memory, Memory::Loading { .. }),
        failure: failure.map(|failure| failure.message),
    }
}

fn describe(
    library: &Library,
    purpose: Purpose,
    in_use: &InUse,
    path: PathBuf,
    entry: Option<&'static Entry>,
) -> ModelView {
    let usage = match &in_use.memory {
        Memory::Loading { path: loading, .. } if *loading == path => Usage::Loading,
        Memory::Loaded(loaded) if *loaded == path => Usage::Loaded,
        _ if in_use.model.as_ref() == Some(&path) => Usage::Chosen,
        _ => Usage::Unused,
    };
    let cancellable = usage == Usage::Loading
        && matches!(in_use.memory, Memory::Loading { cancellable, .. } if cancellable);
    let file = stamp(&path);
    let installed = file.is_some();
    let checked = library.problem(&path);
    let downloads = library.downloads();
    let received = downloads.running.get(&path).map(|running| running.received);
    let failure = in_use.failure.as_ref();
    let failure = failure.filter(|failure| failure.path == path);
    let defect = checked.clone().flatten();
    let usable = installed && defect.is_none();
    let complete = |entry: &Entry| file.is_some_and(|(size, _)| size == entry.remote.size);
    let wanted = entry.filter(|entry| !complete(entry) || defect.is_some());
    let missing = || "RYM cannot find this file.".to_owned();
    let problem = downloads.failures.get(&path).cloned();
    let problem = problem
        .or_else(|| failure.map(|failure| failure.message.clone()))
        .or(defect)
        .or_else(|| (entry.is_none() && !installed).then(missing));
    let ours = entry.is_some_and(|entry| library.files.is_download(entry));
    ModelView {
        title: entry.map_or_else(|| name(&path), |entry| entry.title.into()),
        maker: entry.map(|entry| entry.maker),
        only_language: entry.and_then(|entry| entry.only_language.map(Language::code)),
        rating: entry.and_then(|entry| entry.rating),
        note: entry.and_then(|entry| entry.note),
        place: display(&path),
        size: file
            .map(|(size, _)| size)
            .or(entry.map(|entry| entry.remote.size)),
        source: match entry {
            Some(_) if ours || !installed => Source::Download,
            _ => Source::File,
        },
        installed,
        usable,
        usage,
        cancellable,
        download: wanted.map(|entry| Offer {
            page: entry.page,
            size: entry.remote.size,
        }),
        received,
        removal: match entry {
            Some(_) if ours => Some(Removal::Delete),
            // It stays in the list, so there is something to forget only while it is in use.
            Some(_) if purpose.is_vital() || usage == Usage::Unused => None,
            _ => Some(Removal::Forget),
        },
        checked: checked.is_some(),
        problem,
        path,
    }
}

/// Looks at every file that is new or has changed, in a worker.
pub fn check_files(app: &AppHandle) {
    let app = app.clone();
    thread::spawn(move || {
        // The check of a language model can take seconds.
        publish(&app);
        let library = app.state::<Library>();
        for Group {
            purpose, models, ..
        } in view(&app)
        {
            for model in models {
                if model.checked {
                    continue;
                }
                let Some(stamp) = stamp(&model.path) else {
                    continue;
                };
                let problem = purpose.check(&model.path).err();
                let checked = Checked { stamp, problem };
                library.checked.lock().unwrap().insert(model.path, checked);
                publish(&app);
            }
        }
    });
}

/// Shows the state at the time the main thread gets to it, so the last change always wins.
pub fn publish(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let groups = view(&handle);
        tray::show_speech_models(&handle, speech_menu(&groups));
        let _ = handle.emit(NAME, groups);
    });
}

fn speech_menu(groups: &[Group]) -> SpeechMenu {
    let speech = groups
        .iter()
        .filter(|group| group.purpose == Purpose::Speech);
    let models = speech.flat_map(|group| &group.models);
    let usable = models.filter(|model| model.usable);
    // Until another one has loaded, RYM uses the previous one.
    let in_use = usable
        .clone()
        .find(|model| matches!(model.usage, Usage::Loaded | Usage::Chosen));
    let used = in_use.or_else(|| usable.clone().find(|model| model.usage == Usage::Loading));
    let title = |model: &ModelView| match model.usage {
        Usage::Loading => format!("{} (Loading…)", model.title),
        _ => model.title.clone(),
    };
    SpeechMenu {
        used: used.map(|model| model.path.clone()),
        models: usable
            .map(|model| (model.path.clone(), title(model)))
            .collect(),
    }
}

/// Whether the file can be for this purpose. S1-mini is the only one for [`Purpose::Cleanup`], and is
/// for nothing else.
pub fn fits(purpose: Purpose, path: &Path) -> Result<bool> {
    files::fits(CATALOG, purpose, path)
}

/// The language to transcribe with the model at `path`.
pub fn language(app: &AppHandle, path: &Path) -> Language {
    let entry = app.state::<Library>().files.entry(path);
    entry
        .and_then(|entry| entry.only_language)
        .unwrap_or_default()
}

pub fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Shortens the home folder to `~`.
fn display(path: &Path) -> String {
    let home = std::env::home_dir();
    match home.and_then(|home| path.strip_prefix(home).ok().map(Path::to_owned)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech(title: &str, usage: Usage) -> ModelView {
        ModelView {
            path: title.into(),
            title: title.into(),
            maker: None,
            only_language: None,
            rating: None,
            note: None,
            place: String::new(),
            size: None,
            source: Source::File,
            installed: true,
            usable: true,
            usage,
            cancellable: false,
            download: None,
            received: None,
            removal: None,
            checked: true,
            problem: None,
        }
    }

    #[test]
    fn the_menu_marks_the_model_in_use_until_another_one_has_loaded() {
        let marked = |models: Vec<ModelView>| {
            let menu = speech_menu(&[Group {
                purpose: Purpose::Speech,
                models,
                busy: false,
                failure: None,
            }]);
            let used = menu
                .models
                .into_iter()
                .find(|(path, _)| Some(path) == menu.used.as_ref());
            used.unwrap().1
        };
        let old = || speech("old", Usage::Chosen);
        assert_eq!(marked(vec![speech("new", Usage::Loading), old()]), "old");
        assert_eq!(marked(vec![speech("new", Usage::Loaded), old()]), "new");
        assert_eq!(
            marked(vec![speech("first", Usage::Loading)]),
            "first (Loading…)"
        );
    }
}
