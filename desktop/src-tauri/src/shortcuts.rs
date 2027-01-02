//! The shortcuts in Settings: which keys they are, and picking new ones.

use std::sync::mpsc::Receiver;
use std::sync::{Mutex, MutexGuard};
use std::thread;

use anyhow::Result;
use rym::engine::Pick;
use rym::shortcut::{Key, Shortcuts};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::dictation::Dictation;
use crate::store::Store;

/// The name of the settings file, and of the event with the new [`View`] for every window.
const NAME: &str = "shortcuts";

pub struct ShortcutSettings(Mutex<Current>);

struct Current {
    shortcuts: Shortcuts,
    /// The shortcut that gets the next key.
    picking: Option<Slot>,
    problem: Option<Problem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Slot {
    Hold,
    Toggle,
}

#[derive(Clone, Serialize)]
struct Problem {
    slot: Slot,
    message: String,
}

#[derive(Clone, Serialize)]
pub struct View {
    hold: String,
    toggle: Option<String>,
    picking: Option<Slot>,
    problem: Option<Problem>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    hold: String,
    toggle: Option<String>,
}

impl Default for Saved {
    fn default() -> Self {
        Shortcuts::default().into()
    }
}

impl From<Shortcuts> for Saved {
    fn from(shortcuts: Shortcuts) -> Self {
        Self {
            hold: shortcuts.hold().to_string(),
            toggle: shortcuts.toggle().map(|key| key.to_string()),
        }
    }
}

impl Saved {
    fn parse(&self) -> Result<Shortcuts> {
        let toggle = self.toggle.as_deref().map(str::parse).transpose()?;
        Shortcuts::new(self.hold.parse()?, toggle)
    }
}

impl Current {
    fn view(&self) -> View {
        let Saved { hold, toggle } = self.shortcuts.into();
        View {
            hold,
            toggle,
            picking: self.picking,
            problem: self.problem.clone(),
        }
    }

    /// The shortcuts with `key` in `slot`, or with the default there.
    fn with(&self, slot: Slot, key: Option<Key>) -> Result<Shortcuts, String> {
        let default = Shortcuts::default();
        let (hold, toggle) = (self.shortcuts.hold(), self.shortcuts.toggle());
        let (hold, toggle, taken) = match slot {
            Slot::Hold => (key.unwrap_or(default.hold()), toggle, "hands-free"),
            Slot::Toggle => (hold, key.or(default.toggle()), "push-to-talk"),
        };
        Shortcuts::new(hold, toggle)
            .map_err(|_| format!("{hold} is already the {taken} key. Choose another key."))
    }
}

impl ShortcutSettings {
    pub fn load(store: &Store) -> Self {
        let shortcuts = store.load::<Saved>(NAME).parse().unwrap_or_else(|error| {
            eprintln!("ignoring the saved shortcuts: {error:#}");
            Shortcuts::default()
        });
        Self(Mutex::new(Current {
            shortcuts,
            picking: None,
            problem: None,
        }))
    }

    fn current(&self) -> MutexGuard<'_, Current> {
        self.0.lock().unwrap()
    }

    /// Runs `apply` before the shortcuts can change again.
    pub fn with<T>(&self, apply: impl FnOnce(Shortcuts) -> T) -> T {
        apply(self.current().shortcuts)
    }
}

#[tauri::command]
pub fn shortcuts(settings: State<ShortcutSettings>) -> View {
    settings.current().view()
}

/// Gives the next key to `slot`.
#[tauri::command]
pub fn pick_shortcut(app: AppHandle, slot: Slot) {
    let settings = app.state::<ShortcutSettings>();
    let mut current = settings.current();
    let picks = app.state::<Dictation>().engine(|engine| engine.pick_key());
    current.picking = picks.is_some().then_some(slot);
    current.problem = picks.is_none().then(|| Problem {
        slot,
        message: "Finish the setup above first, then choose a key.".into(),
    });
    publish(&app, &current);
    if let Some(picks) = picks {
        let app = app.clone();
        thread::spawn(move || follow(&app, slot, picks));
    }
}

#[tauri::command]
pub fn cancel_pick(app: AppHandle) {
    cancel(&app);
}

#[tauri::command]
pub fn reset_shortcut(app: AppHandle, slot: Slot) {
    change(
        &app,
        &mut app.state::<ShortcutSettings>().current(),
        slot,
        None,
    );
}

pub fn cancel(app: &AppHandle) {
    let settings = app.state::<ShortcutSettings>();
    let mut current = settings.current();
    if current.picking.is_some() {
        stop_picking(app, &mut current);
        current.problem = None;
        publish(app, &current);
    }
}

fn stop_picking(app: &AppHandle, current: &mut Current) {
    current.picking = None;
    app.state::<Dictation>()
        .engine(|engine| engine.cancel_pick());
}

fn follow(app: &AppHandle, slot: Slot, picks: Receiver<Pick>) {
    for pick in picks {
        let settings = app.state::<ShortcutSettings>();
        let mut current = settings.current();
        // The key came just before a click on Cancel or on the other shortcut.
        if current.picking != Some(slot) {
            return;
        }
        match pick {
            Pick::Key(key) => change(app, &mut current, slot, Some(key)),
            Pick::Unusable => {
                current.problem = Some(Problem {
                    slot,
                    message: "Press one key alone: a modifier key, or F13 to F20.".into(),
                });
                publish(app, &current);
            }
            Pick::Cancelled => {
                current.picking = None;
                current.problem = None;
                publish(app, &current);
            }
        }
    }
}

/// Saves and applies a new key, or keeps everything as it was and says why.
fn change(app: &AppHandle, current: &mut Current, slot: Slot, key: Option<Key>) {
    // This can be a reset during the pick of the other shortcut.
    stop_picking(app, current);
    let changed = current.with(slot, key).and_then(|shortcuts| {
        let saved = app.state::<Store>().save(NAME, &Saved::from(shortcuts));
        saved.map_err(|error| format!("{error:#}"))?;
        Ok(shortcuts)
    });
    current.problem = match changed {
        Ok(shortcuts) => {
            current.shortcuts = shortcuts;
            let applied = app
                .state::<Dictation>()
                .engine(|engine| engine.watch_hotkey(shortcuts));
            if let Some(Err(error)) = applied {
                eprintln!("cannot change the shortcuts: {error:#}");
            }
            None
        }
        Err(message) => Some(Problem { slot, message }),
    };
    publish(app, current);
}

/// Call it before you release `current`, so that the windows hear of changes in order.
fn publish(app: &AppHandle, current: &Current) {
    let _ = app.emit(NAME, current.view());
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULT: &str = if cfg!(target_os = "macos") {
        "Right Option"
    } else {
        "Right Control"
    };

    fn saved(hold: &str, toggle: Option<&str>) -> Saved {
        Saved {
            hold: hold.into(),
            toggle: toggle.map(Into::into),
        }
    }

    #[test]
    fn saved_shortcuts_return_after_a_restart_and_bad_ones_do_not() {
        let dir = std::env::temp_dir().join(format!("rym-shortcuts-{}", std::process::id()));
        let store = Store::new(dir.clone());
        let load = || Saved::from(ShortcutSettings::load(&store).current().shortcuts);
        let keys = |saved: Saved| (saved.hold, saved.toggle);
        let default = (DEFAULT.to_owned(), None);
        assert_eq!(keys(load()), default);
        store.save(NAME, &saved("F13", Some("F14"))).unwrap();
        assert_eq!(keys(load()), ("F13".into(), Some("F14".into())));
        for bad in [saved("A", None), saved("F13", Some("F13"))] {
            store.save(NAME, &bad).unwrap();
            assert_eq!(keys(load()), default);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_taken_key_is_refused_and_a_reset_restores_the_default() {
        let current = Current {
            shortcuts: saved("F13", Some(DEFAULT)).parse().unwrap(),
            picking: None,
            problem: None,
        };
        let key = |name: &str| Some(name.parse().unwrap());
        assert_eq!(
            current.with(Slot::Toggle, key("F13")).unwrap_err(),
            "F13 is already the push-to-talk key. Choose another key."
        );
        assert_eq!(
            current.with(Slot::Hold, None).unwrap_err(),
            format!("{DEFAULT} is already the hands-free key. Choose another key.")
        );
        let off = current.with(Slot::Toggle, None).unwrap();
        assert_eq!((off.hold().to_string(), off.toggle()), ("F13".into(), None));
        let moved = current.with(Slot::Hold, key("F14")).unwrap();
        assert_eq!(moved.hold().to_string(), "F14");
        assert_eq!(moved.toggle(), key(DEFAULT));
    }
}
