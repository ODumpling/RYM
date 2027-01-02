//! Finds a newer release and puts it in the place of this app.
//!
//! RYM asks only if the user wants that: with a button, or by itself once they turned it on. The address
//! and the public key are in `tauri.conf.json`. "Make a release" in README.md says
//! how a release is signed.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, async_runtime};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::archive::SavedMeetings;
use crate::dictation::Dictation;
use crate::meeting::{Meetings, Stage};
use crate::platform::CAN_UPDATE;
use crate::store::Store;
use crate::{place, tray};

/// The name of the settings file, and of the event with the new [`View`] for every window.
const NAME: &str = "updates";

const PAGE: &str = "github.com/ODumpling/RYM/releases";

/// How often RYM looks by itself while it runs.
const PACE: Duration = Duration::from_secs(24 * 60 * 60);
/// How long a check may take.
const CHECK: Duration = Duration::from_secs(30);
/// How long a server may say nothing. A slow download may take as long as it needs.
const SILENCE: Duration = Duration::from_secs(60);

pub struct Updates {
    store: Store,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    automatic: bool,
    work: Work,
    found: Option<Update>,
    /// How the last work that the user asked for ended.
    note: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
enum Work {
    #[default]
    None,
    Checking,
    Downloading {
        received: u64,
        /// `None` if the server does not say it.
        size: Option<u64>,
    },
    Installing,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    automatic: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    /// What runs now.
    version: String,
    can_update: bool,
    automatic: bool,
    work: Work,
    /// The version that RYM can install.
    found: Option<String>,
    note: Option<String>,
}

impl Updates {
    pub fn load(store: &Store) -> Self {
        let Saved { automatic } = store.load(NAME);
        Self {
            store: store.clone(),
            inner: Mutex::new(Inner {
                automatic,
                ..Inner::default()
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }
}

/// Looks for an update at the start and then once a day, whenever the user wants that.
pub fn watch(app: &AppHandle) {
    if !CAN_UPDATE {
        return;
    }
    let app = app.clone();
    thread::spawn(move || {
        loop {
            let automatic = app.state::<Updates>().lock().automatic;
            if automatic {
                check(&app, false);
            }
            thread::sleep(PACE);
        }
    });
}

/// For the item in the menu bar. Call it on the main thread.
pub fn show(app: &AppHandle) {
    place::open(app, place::UPDATES);
    let found = app.state::<Updates>().lock().found.is_some();
    if !found {
        check_for_updates(app.clone());
    }
}

#[tauri::command]
pub fn updates(app: AppHandle) -> View {
    view(&app)
}

#[tauri::command]
pub fn enable_update_checks(app: AppHandle, updates: State<Updates>, enabled: bool) {
    if let Err(error) = updates.store.save(NAME, &Saved { automatic: enabled }) {
        eprintln!("{error:#}");
    }
    updates.lock().automatic = enabled;
    publish(&app);
    if enabled {
        check_for_updates(app);
    }
}

#[tauri::command]
pub fn check_for_updates(app: AppHandle) {
    thread::spawn(move || check(&app, true));
}

#[tauri::command]
pub fn install_update(app: AppHandle) {
    thread::spawn(move || {
        let Some(update) = app.state::<Updates>().lock().found.clone() else {
            return;
        };
        let start = Work::Downloading {
            received: 0,
            size: None,
        };
        if !begin(&app, start) {
            return;
        }
        let result = install(&app, &update);
        end(&app, |inner| match result {
            // RYM quits now.
            Ok(None) => inner.work = Work::Installing,
            Ok(Some(busy)) => inner.note = Some(busy.into()),
            Err(error) => {
                eprintln!("no update: {error:#}");
                // The release can have changed since RYM looked.
                inner.found = None;
                inner.note = Some(format!(
                    "RYM could not install the update. Try again, or download it from {PAGE}. RYM \
                     must be in a folder that you can change, such as Applications."
                ));
            }
        });
    });
}

/// Returns false if RYM already does something here.
fn begin(app: &AppHandle, work: Work) -> bool {
    {
        let updates = app.state::<Updates>();
        let mut inner = updates.lock();
        if inner.work != Work::None {
            return false;
        }
        inner.work = work;
        inner.note = None;
    }
    publish(app);
    true
}

fn end(app: &AppHandle, change: impl FnOnce(&mut Inner)) {
    {
        let updates = app.state::<Updates>();
        let mut inner = updates.lock();
        inner.work = Work::None;
        change(&mut inner);
    }
    publish(app);
}

/// Only an answer that the user waits for needs a note, if there is no update.
fn check(app: &AppHandle, asked: bool) {
    if !begin(app, Work::Checking) {
        return;
    }
    let found = look(app);
    end(app, |inner| match found {
        Ok(Some(update)) => inner.found = Some(update),
        Ok(None) => {
            inner.found = None;
            inner.note = asked.then(|| "This is the latest version.".into());
        }
        Err(error) => {
            eprintln!("cannot look for an update: {error:#}");
            inner.note = asked.then(|| {
                "RYM could not look for an update. Check your internet connection and try again."
                    .into()
            });
        }
    });
}

fn look(app: &AppHandle) -> Result<Option<Update>> {
    let updater = app
        .updater_builder()
        .timeout(CHECK)
        .configure_client(|client| client.read_timeout(SILENCE))
        .build()?;
    Ok(async_runtime::block_on(updater.check())?)
}

/// Returns what the user has to finish first, if anything. Otherwise RYM quits and opens again.
fn install(app: &AppHandle, update: &Update) -> Result<Option<&'static str>> {
    let program = std::env::current_exe()?;
    // Without one, the updater would replace the folder with the program.
    let bundle = bundle(&program).context("this is not RYM.app")?;
    if let Some(busy) = busy(app) {
        return Ok(Some(busy));
    }
    let mut received = 0;
    let mut shown = 0;
    let progress = |chunk: usize, size: Option<u64>| {
        received += chunk as u64;
        if received - shown >= 1 << 18 {
            shown = received;
            app.state::<Updates>().lock().work = Work::Downloading { received, size };
            publish(app);
        }
    };
    // This also checks the signature.
    let package = async_runtime::block_on(update.download(progress, || ()))?;
    app.state::<Updates>().lock().work = Work::Installing;
    publish(app);
    // The user can have begun something meanwhile.
    if let Some(busy) = busy(app) {
        return Ok(Some(busy));
    }
    update.install(package)?;
    open_after_exit(&bundle)?;
    app.exit(0);
    Ok(None)
}

fn busy(app: &AppHandle) -> Option<&'static str> {
    if app.state::<Meetings>().view().stage != Stage::Idle {
        Some("Stop the meeting first. Then install the update.")
    } else if app.state::<SavedMeetings>().is_working() {
        Some("RYM still works on a saved meeting. Install the update when that is done.")
    } else if app.state::<Dictation>().has_takes() {
        Some("Finish your dictation first. Then install the update.")
    } else {
        None
    }
}

/// The `.app` folder that this program is in.
fn bundle(program: &Path) -> Option<PathBuf> {
    let bundle = program.ancestors().nth(3)?;
    let inside = bundle.join("Contents/MacOS") == program.parent()?;
    (inside && bundle.extension()? == "app").then(|| bundle.into())
}

/// Not a restart by Tauri, because the new app would start while this one still has the lock, and quit.
fn open_after_exit(bundle: &Path) -> Result<()> {
    Command::new("/bin/sh")
        .args([
            "-c",
            r#"while kill -0 "$1" 2>/dev/null; do sleep 0.1; done; exec /usr/bin/open "$2""#,
            "sh",
            &std::process::id().to_string(),
        ])
        .arg(bundle)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot open RYM again")?;
    Ok(())
}

fn view(app: &AppHandle) -> View {
    let updates = app.state::<Updates>();
    let inner = updates.lock();
    View {
        version: app.package_info().version.to_string(),
        can_update: CAN_UPDATE,
        automatic: inner.automatic,
        work: inner.work,
        found: inner.found.as_ref().map(|update| update.version.clone()),
        note: inner.note.clone(),
    }
}

fn publish(app: &AppHandle) {
    let view = view(app);
    tray::show_update(app, view.found.as_deref());
    let _ = app.emit(NAME, view);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_app_can_be_replaced() {
        let app = Path::new("/Applications/RYM.app");
        let program = app.join("Contents/MacOS/rym-desktop");
        assert_eq!(bundle(&program).as_deref(), Some(app));
        for other in [
            "/src/rym/target/release/rym-desktop",
            "/RYM.app/target/release/rym-desktop",
            "/src/RYM/Contents/MacOS/rym-desktop",
            "/rym-desktop",
        ] {
            assert_eq!(bundle(Path::new(other)), None, "{other}");
        }
    }

    /// Without the version in the signature, a false answer could pass an old release off as a new one.
    #[test]
    fn an_update_needs_a_signature_for_its_version() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let updater = &config["plugins"]["updater"];
        assert_eq!(updater["requireSignedVersion"], true);
        assert_eq!(updater["endpoints"][0], "https://rym.ox7.dev/latest.json");
    }
}
