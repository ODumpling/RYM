//! Which mode a take gets: the one chosen for it alone, then the one for the app in use, then the
//! default.

use std::path::Path;
use std::ptr::NonNull;
use std::sync::{Mutex, MutexGuard};

use block2::RcBlock;
use objc2_app_kit::{
    NSRunningApplication, NSWorkspace, NSWorkspaceDidActivateApplicationNotification,
};
use objc2_foundation::{NSBundle, NSNotification, NSString};
use rym::mode::{Mode, PickMode};
use rym::target;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

use crate::formatting;
use crate::modes::{self, Modes};
use crate::sharing::Sharing;
use crate::store::Store;
use crate::tray;

/// The name of the settings file, and of the event with the new rules for every window.
const NAME: &str = "apps";

pub struct Apps {
    store: Store,
    rules: Mutex<Vec<Rule>>,
    once: Mutex<Option<Once>>,
}

/// The mode for one app. Each app has at most one rule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    /// The bundle identifier.
    app: String,
    name: String,
    /// The ID of a mode, which the user can have deleted since. Then the default applies.
    mode: String,
    enabled: bool,
}

/// The mode that the user chose for one take. A take that is cancelled does not use it up, because
/// the push-to-talk key also starts and cancels one when it types a special character.
struct Once {
    mode: String,
    /// Whether the last take that started has it. If not, that take began before the choice.
    picked: bool,
}

fn choose(modes: &modes::Current, once: Option<&str>, rules: &[Rule], app: Option<&str>) -> Mode {
    let rule = rules
        .iter()
        .find(|rule| rule.enabled && Some(rule.app.as_str()) == app)
        .map(|rule| rule.mode.as_str());
    [once, rule]
        .into_iter()
        .flatten()
        .find_map(|id| modes.mode(id))
        .unwrap_or_else(|| modes.default_mode())
}

impl Apps {
    pub fn load(store: &Store) -> Self {
        Self {
            store: store.clone(),
            rules: Mutex::new(store.load(NAME)),
            once: Mutex::default(),
        }
    }

    fn rules(&self) -> MutexGuard<'_, Vec<Rule>> {
        self.rules.lock().unwrap()
    }

    fn once(&self) -> MutexGuard<'_, Option<Once>> {
        self.once.lock().unwrap()
    }

    /// The mode for a take that starts now in `app`.
    fn pick(&self, modes: &modes::Current, app: Option<&str>) -> Mode {
        let mut once = self.once();
        if let Some(once) = &mut *once {
            once.picked = true;
        }
        let once = once.as_ref().map(|once| once.mode.as_str());
        choose(modes, once, &self.rules(), app)
    }

    fn recorded(&self) {
        self.once().take_if(|once| once.picked);
    }

    /// `None` goes back to the rules.
    fn use_once(&self, mode: Option<&str>) {
        *self.once() = mode.map(|mode| Once {
            mode: mode.into(),
            picked: false,
        });
    }

    /// Saves the change, or keeps everything as it was and says why.
    fn change(
        &self,
        change: impl FnOnce(&mut Vec<Rule>) -> Result<(), String>,
    ) -> Result<Vec<Rule>, String> {
        let mut next = self.rules().clone();
        change(&mut next)?;
        self.store
            .save(NAME, &next)
            .map_err(|error| format!("{error:#}"))?;
        *self.rules() = next.clone();
        Ok(next)
    }
}

fn add(rules: &mut Vec<Rule>, path: &Path, mode: &str) -> Result<(), String> {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let bundle = NSBundle::bundleWithPath(&NSString::from_str(&path.to_string_lossy()));
    let app = bundle
        .and_then(|bundle| bundle.bundleIdentifier())
        .ok_or_else(|| format!("{name} has no bundle identifier, so RYM cannot recognize it."))?
        .to_string();
    if let Some(rule) = rules.iter().find(|rule| rule.app == app) {
        return Err(format!("{} is already in the list.", rule.name));
    }
    rules.push(Rule {
        app,
        name: name.into(),
        mode: mode.into(),
        enabled: true,
    });
    Ok(())
}

/// Picks the mode of each take from the app that has the keyboard when it starts.
pub struct Picker(pub AppHandle);

impl PickMode for Picker {
    fn pick(&self) -> Mode {
        let app = target::app()
            .and_then(NSRunningApplication::runningApplicationWithProcessIdentifier)
            .and_then(|app| app.bundleIdentifier())
            .map(|id| id.to_string());
        let modes = self.0.state::<Modes>();
        let modes = modes.current();
        formatting::mode(self.0.state::<Apps>().pick(&modes, app.as_deref()))
    }

    /// The event about it brings the menu bar up to date.
    fn recorded(&self) {
        self.0.state::<Apps>().recorded();
    }
}

/// Shows in the menu bar which mode the next take gets in the app in front. Call it on the main
/// thread.
pub fn show(app: &AppHandle) {
    let front = NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .and_then(|front| front.bundleIdentifier())
        .map(|id| id.to_string());
    let modes = app.state::<Modes>().current().clone();
    let apps = app.state::<Apps>();
    let once = apps.once().as_ref().map(|once| once.mode.clone());
    let once = once.filter(|id| modes.mode(id).is_some());
    let next = choose(&modes, once.as_deref(), &apps.rules(), front.as_deref());
    tray::show_modes(
        app,
        tray::ModeMenu {
            modes,
            once,
            next,
            is_sharing: app.state::<Sharing>().count() > 0,
        },
    );
}

/// Keeps the menu bar up to date with the app in front. Call it on the main thread.
pub fn watch(app: &AppHandle) {
    let app = app.clone();
    let on_activation = RcBlock::new(move |_: NonNull<NSNotification>| show(&app));
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    let observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSWorkspaceDidActivateApplicationNotification),
            None,
            None,
            &on_activation,
        )
    };
    // It watches for as long as the app runs.
    std::mem::forget(observer);
}

/// Gives the next take this mode, or `None` for the usual one. RYM forgets it when it quits.
pub fn use_once(app: &AppHandle, mode: Option<&str>) {
    app.state::<Apps>().use_once(mode);
    show(app);
}

/// Call it on the main thread, which makes one change after the other.
fn change(app: &AppHandle, change: impl FnOnce(&mut Vec<Rule>) -> Result<(), String>) {
    match app.state::<Apps>().change(change) {
        Ok(rules) => {
            show(app);
            let _ = app.emit(NAME, rules);
        }
        Err(problem) => app
            .dialog()
            .message(problem)
            .title("RYM could not change the apps")
            .kind(MessageDialogKind::Error)
            .show(|_| {}),
    }
}

#[tauri::command]
pub fn apps(apps: State<Apps>) -> Vec<Rule> {
    apps.rules().clone()
}

/// Lets the user choose an app, which starts with the default mode.
#[tauri::command]
pub fn add_app(window: WebviewWindow) {
    let app = window.app_handle().clone();
    app.dialog()
        .file()
        .set_parent(&window)
        .set_directory("/Applications")
        .add_filter("App", &["app"])
        .pick_file(move |file| {
            let Some(path) = file.and_then(|file| file.into_path().ok()) else {
                return;
            };
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                let mode = handle.state::<Modes>().current().selected.clone();
                change(&handle, |rules| add(rules, &path, &mode));
            });
        });
}

#[tauri::command]
pub fn set_app_mode(app: AppHandle, id: &str, mode: String) {
    change_rule(&app, id, |rule| rule.mode = mode);
}

#[tauri::command]
pub fn enable_app(app: AppHandle, id: &str, enabled: bool) {
    change_rule(&app, id, |rule| rule.enabled = enabled);
}

fn change_rule(app: &AppHandle, id: &str, make: impl FnOnce(&mut Rule)) {
    change(app, |rules| {
        rules.iter_mut().find(|rule| rule.app == id).map(make);
        Ok(())
    });
}

#[tauri::command]
pub fn remove_app(app: AppHandle, id: &str) {
    change(&app, |rules| {
        rules.retain(|rule| rule.app != id);
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::Duration;

    use rym::audio::Clip;
    use rym::engine::{Engine, Event, TakeId};
    use rym::format::Formatter;
    use rym::mode::CustomMode;
    use rym::paste::{Delivery, Skipped};

    use super::*;
    use crate::modes::{CLEAN, PLAIN};

    const MAIL: &str = "com.apple.mail";
    const EDITOR: &str = "com.apple.TextEdit";

    /// A temporary settings folder.
    struct Data(PathBuf);

    impl Data {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("rym-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn load(&self) -> Apps {
            Apps::load(&Store::new(self.0.clone()))
        }
    }

    impl Drop for Data {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Plain and one mode for each of these IDs, which are also the names.
    fn modes(selected: &str, custom: &[&str]) -> modes::Current {
        let mode = |id: &&str| CustomMode {
            id: (*id).into(),
            name: (*id).into(),
            prompt: String::new(),
            examples: Vec::new(),
            context: Default::default(),
            model: Default::default(),
        };
        modes::Current {
            selected: selected.into(),
            custom: custom.iter().map(mode).collect(),
            ..Default::default()
        }
    }

    fn rule(app: &str, mode: &str) -> Rule {
        Rule {
            app: app.into(),
            name: app.into(),
            mode: mode.into(),
            enabled: true,
        }
    }

    #[test]
    fn the_choice_for_one_take_wins_over_the_app_and_the_app_over_the_default() {
        let modes = modes("notes", &["notes", "email"]);
        let off = Rule {
            enabled: false,
            ..rule("off", "email")
        };
        let rules = [
            rule(MAIL, "email"),
            rule(EDITOR, PLAIN),
            rule("old", "deleted"),
            rule("tidy", CLEAN),
            off,
        ];
        for (once, app, expected) in [
            (None, Some(MAIL), "email"),
            (None, Some(EDITOR), "Plain"),
            (None, Some("unknown"), "notes"),
            // An app without a bundle identifier.
            (None, None, "notes"),
            (None, Some("off"), "notes"),
            (None, Some("old"), "notes"),
            (Some(PLAIN), Some(MAIL), "Plain"),
            (None, Some("tidy"), "Clean"),
            (Some(CLEAN), Some(MAIL), "Clean"),
            (Some("email"), None, "email"),
            (Some("deleted"), Some(MAIL), "email"),
            (Some("deleted"), Some("old"), "notes"),
        ] {
            let mode = choose(&modes, once, &rules, app);
            assert_eq!(modes::name(&mode), expected, "{once:?} in {app:?}");
        }
    }

    #[test]
    fn rules_are_made_from_installed_apps_and_survive_a_restart() {
        let data = Data::new("apps-rules");
        let nameless = data.0.join("Nameless.app");
        fs::create_dir(&nameless).unwrap();
        let mail = Path::new("/System/Applications/Mail.app");
        let editor = Path::new("/System/Applications/TextEdit.app");
        let apps = data.load();
        assert_eq!(*apps.rules(), []);
        apps.change(|rules| add(rules, mail, "email")).unwrap();
        apps.change(|rules| add(rules, editor, PLAIN)).unwrap();
        for (path, problem) in [
            (mail, "Mail is already in the list."),
            (
                &nameless,
                "Nameless has no bundle identifier, so RYM cannot recognize it.",
            ),
        ] {
            let refused = apps.change(|rules| add(rules, path, PLAIN));
            assert_eq!(refused.unwrap_err(), problem);
        }

        let apps = data.load();
        let named = |app, name: &str, mode| Rule {
            name: name.into(),
            ..rule(app, mode)
        };
        let expected = [
            named(MAIL, "Mail", "email"),
            named(EDITOR, "TextEdit", PLAIN),
        ];
        assert_eq!(*apps.rules(), expected);
    }

    #[test]
    fn a_change_that_cannot_be_saved_is_not_made() {
        let data = Data::new("apps-disk");
        let apps = data.load();
        fs::remove_dir_all(&data.0).unwrap();
        fs::write(&data.0, "").unwrap();
        let add = |rules: &mut Vec<Rule>| {
            rules.push(rule(MAIL, PLAIN));
            Ok(())
        };
        assert!(apps.change(add).is_err());
        assert_eq!(*apps.rules(), []);
        fs::remove_file(&data.0).unwrap();
    }

    /// An engine whose takes start in the app that `front` names.
    struct Desk {
        apps: Arc<Apps>,
        front: Arc<Mutex<Option<&'static str>>>,
        engine: Engine,
        events: Receiver<Event>,
        /// What the transcriber hears in each take.
        heard: Sender<&'static str>,
        _data: Data,
    }

    struct Front(Arc<Apps>, Arc<Mutex<Option<&'static str>>>);

    impl PickMode for Front {
        fn pick(&self) -> Mode {
            let front = *self.1.lock().unwrap();
            self.0.pick(&modes("notes", &["notes", "email"]), front)
        }

        fn recorded(&self) {
            self.0.recorded();
        }
    }

    impl Desk {
        fn new(name: &str) -> Self {
            let data = Data::new(name);
            let apps = Arc::new(data.load());
            let rules = vec![rule(MAIL, "email"), rule(EDITOR, PLAIN)];
            *apps.rules() = rules;
            let front = Arc::new(Mutex::new(None));
            let clip = Clip::from_interleaved(&[0.0; 1600], 1, Clip::RATE).unwrap();
            let (heard, hears) = channel::<&str>();
            // Like the real one, it delivers only to the app where the take started.
            let app = front.clone();
            let aim = move || {
                let (app, start) = (app.clone(), *app.lock().unwrap());
                move |_: &str| match *app.lock().unwrap() == start {
                    true => Ok(Delivery::Confirmed),
                    false => Ok(Delivery::Skipped(Skipped::FocusChanged)),
                }
            };
            let (engine, events) = Engine::with_formatter(
                Box::new(clip),
                Formatter {
                    mode: Box::new(Front(apps.clone(), front.clone())),
                    ..Default::default()
                },
                move |_: &Clip| Ok(hears.recv()?.to_owned()),
                aim,
            );
            Self {
                apps,
                front,
                engine,
                events,
                heard,
                _data: data,
            }
        }

        fn go_to(&self, app: Option<&'static str>) {
            *self.front.lock().unwrap() = app;
        }

        fn wait<T>(&self, wanted: impl Fn(Event) -> Option<T>) -> T {
            loop {
                let event = self.events.recv_timeout(Duration::from_secs(5)).unwrap();
                if let Some(found) = wanted(event) {
                    return found;
                }
            }
        }

        /// Starts a take and returns the mode that it shows.
        fn start(&self) -> String {
            self.engine.start();
            self.wait(|event| match event {
                Event::Recording { mode, .. } => Some(modes::name(&mode).to_owned()),
                _ => None,
            })
        }

        fn cancel(&self) {
            self.engine.cancel();
            self.wait(|event| matches!(event, Event::Cancelled { .. }).then_some(()));
        }

        /// Ends the recording.
        fn stop(&self) {
            self.engine.stop();
            self.wait(|event| matches!(event, Event::Transcribing { .. }).then_some(()));
        }

        /// Starts and finishes a take.
        fn take(&self) -> String {
            let mode = self.start();
            self.stop();
            mode
        }
    }

    #[test]
    fn a_take_keeps_its_mode_when_the_focus_moves_and_is_not_pasted_there() {
        let desk = Desk::new("apps-focus");
        desk.go_to(Some(MAIL));
        assert_eq!(desk.take(), "email");
        // While the first take is transcribed.
        desk.go_to(Some(EDITOR));
        assert_eq!(desk.take(), "Plain");
        desk.heard.send("text").unwrap();
        desk.heard.send("text").unwrap();
        let ends: Vec<_> = (0..4)
            .map(|_| {
                desk.wait(|event| match event {
                    Event::Transcribed { take, mode, .. } => {
                        Some((take, modes::name(&mode).to_owned()))
                    }
                    Event::Delivered { take, delivery, .. } => {
                        Some((take, format!("{delivery:?}")))
                    }
                    _ => None,
                })
            })
            .collect();
        let expected = [
            (1, "email"),
            (1, "Skipped(FocusChanged)"),
            (2, "Plain"),
            (2, "Confirmed"),
        ];
        assert_eq!(ends, expected.map(|(take, end)| (TakeId(take), end.into())));
    }

    #[test]
    fn the_choice_for_one_take_is_used_up_by_the_next_recording_that_ends() {
        let desk = Desk::new("apps-once");
        desk.go_to(Some(MAIL));
        desk.apps.use_once(Some("notes"));
        // As when the user types a character with the push-to-talk key.
        assert_eq!(desk.start(), "notes");
        desk.cancel();
        // Also in another app, and without a word in it.
        desk.go_to(Some(EDITOR));
        assert_eq!(desk.take(), "notes");
        desk.heard.send("").unwrap();
        assert_eq!(desk.take(), "Plain");

        // Chosen during a take, it is for the one after that.
        assert_eq!(desk.start(), "Plain");
        desk.apps.use_once(Some("email"));
        desk.stop();
        assert_eq!(desk.take(), "email");

        desk.apps.use_once(Some("email"));
        desk.apps.use_once(None);
        assert_eq!(desk.take(), "Plain");
    }
}
