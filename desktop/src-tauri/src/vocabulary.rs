//! Names to spell right and phrases to replace in every dictation. It never leaves this Mac.

mod matching;

use std::sync::{Mutex, MutexGuard};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use self::matching::{Phrase, replace};
use crate::store::Store;

/// The name of the settings file, and of the event with all entries for every window.
const NAME: &str = "vocabulary";

pub struct Vocabulary {
    store: Store,
    entries: Mutex<Vec<Entry>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    id: u64,
    /// What to replace. `None` is a term: `written` itself, in any case.
    spoken: Option<String>,
    written: String,
    enabled: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    /// The newest first.
    entries: Vec<Entry>,
}

impl Entry {
    fn heard(&self) -> &str {
        self.spoken.as_ref().unwrap_or(&self.written)
    }

    fn phrase(&self) -> Option<Phrase> {
        Phrase::new(self.heard())
    }
}

impl Vocabulary {
    pub fn load(store: &Store) -> Self {
        let Saved { entries } = store.load(NAME);
        Self {
            store: store.clone(),
            entries: Mutex::new(entries),
        }
    }

    fn entries(&self) -> MutexGuard<'_, Vec<Entry>> {
        self.entries.lock().unwrap()
    }

    /// The text with the enabled entries applied.
    pub fn apply(&self, text: &str) -> String {
        let entries = self.entries();
        let enabled: Vec<_> = entries
            .iter()
            .filter(|entry| entry.enabled)
            .filter_map(|entry| Some((entry.phrase()?, entry.written.as_str())))
            .collect();
        replace(text, &enabled)
    }

    /// Saves the changed entries, or keeps everything as it was and says why. `publish` runs before
    /// the next change, so that the windows hear of changes in order.
    fn change(
        &self,
        publish: impl FnOnce(&[Entry]),
        change: impl FnOnce(&mut Vec<Entry>) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut entries = self.entries();
        let mut changed = Saved {
            entries: entries.clone(),
        };
        change(&mut changed.entries)?;
        self.store
            .save(NAME, &changed)
            .map_err(|error| format!("RYM could not save the vocabulary: {error:#}."))?;
        *entries = changed.entries;
        publish(&entries);
        Ok(())
    }
}

/// Changes the entry with this ID, or adds one.
fn put(
    entries: &mut Vec<Entry>,
    id: Option<u64>,
    spoken: &str,
    written: &str,
) -> Result<(), String> {
    let (spoken, written) = (spoken.trim(), written.trim());
    if written.is_empty() {
        return Err("Enter what RYM should write.".into());
    }
    let known = entries.iter().position(|entry| Some(entry.id) == id);
    let last = entries.iter().map(|entry| entry.id).max();
    let new = Entry {
        id: known.map_or(last.map_or(0, |last| last + 1), |at| entries[at].id),
        spoken: (!spoken.is_empty()).then(|| spoken.into()),
        written: written.into(),
        enabled: known.is_none_or(|at| entries[at].enabled),
    };
    let phrase = new.phrase();
    if phrase.is_none() {
        return Err("Enter at least one letter or digit for RYM to hear.".into());
    }
    // Also a disabled one, so that you can always enable it.
    let same = |entry: &&Entry| entry.id != new.id && entry.phrase() == phrase;
    if let Some(taken) = entries.iter().find(same) {
        return Err(format!(
            "“{}” is already in the vocabulary. Edit that entry instead.",
            taken.heard()
        ));
    }
    match known {
        Some(at) => entries[at] = new,
        None => entries.insert(0, new),
    }
    Ok(())
}

fn change(
    app: &AppHandle,
    change: impl FnOnce(&mut Vec<Entry>) -> Result<(), String>,
) -> Result<(), String> {
    let publish = |entries: &[Entry]| {
        let _ = app.emit(NAME, entries);
    };
    app.state::<Vocabulary>().change(publish, change)
}

#[tauri::command]
pub fn vocabulary(vocabulary: State<Vocabulary>) -> Vec<Entry> {
    vocabulary.entries().clone()
}

/// Without an ID, adds an entry. An empty `spoken` makes it a term.
#[tauri::command]
pub fn save_word(
    app: AppHandle,
    id: Option<u64>,
    spoken: &str,
    written: &str,
) -> Result<(), String> {
    change(&app, |entries| put(entries, id, spoken, written))
}

#[tauri::command]
pub fn enable_word(app: AppHandle, id: u64, enabled: bool) -> Result<(), String> {
    change(&app, |entries| {
        for entry in entries.iter_mut().filter(|entry| entry.id == id) {
            entry.enabled = enabled;
        }
        Ok(())
    })
}

#[tauri::command]
pub fn delete_word(app: AppHandle, id: u64) -> Result<(), String> {
    change(&app, |entries| {
        entries.retain(|entry| entry.id != id);
        Ok(())
    })
}

#[tauri::command]
pub fn preview_vocabulary(vocabulary: State<Vocabulary>, text: &str) -> String {
    vocabulary.apply(text)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("rym-vocabulary-{name}-{}", std::process::id());
            Self(std::env::temp_dir().join(name))
        }

        fn load(&self) -> Vocabulary {
            Vocabulary::load(&Store::new(self.0.clone()))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    impl Vocabulary {
        fn put(&self, id: Option<u64>, spoken: &str, written: &str) -> Result<(), String> {
            self.change(|_| {}, |entries| put(entries, id, spoken, written))
        }

        fn id(&self, written: &str) -> Option<u64> {
            let entries = self.entries();
            let found = entries.iter().find(|entry| entry.written == written);
            found.map(|entry| entry.id)
        }

        fn enable(&self, written: &str, enabled: bool) {
            let id = self.id(written);
            let enable = |entries: &mut Vec<Entry>| {
                let entry = entries.iter_mut().find(|entry| Some(entry.id) == id);
                entry.unwrap().enabled = enabled;
                Ok(())
            };
            self.change(|_| {}, enable).unwrap();
        }
    }

    #[test]
    fn entries_are_applied_and_return_after_a_restart() {
        let folder = Folder::new("restart");
        let vocabulary = folder.load();
        let said = "Open github with my email by the way.";
        assert_eq!(vocabulary.apply(said), said);
        vocabulary.put(None, "", " GitHub ").unwrap();
        vocabulary
            .put(None, " my email ", "me@example.com")
            .unwrap();
        vocabulary.put(None, "by the way", "BTW").unwrap();
        vocabulary.enable("BTW", false);
        let written = "Open GitHub with me@example.com by the way.";
        assert_eq!(vocabulary.apply(said), written);
        let restarted = folder.load();
        assert_eq!(*restarted.entries(), *vocabulary.entries());
        assert_eq!(restarted.apply(said), written);
    }

    #[test]
    fn an_edit_keeps_the_place_and_the_switch_and_a_refused_one_changes_nothing() {
        let folder = Folder::new("edit");
        let vocabulary = folder.load();
        for (spoken, written) in [("one", "1"), ("two", "2"), ("", "Tauri")] {
            vocabulary.put(None, spoken, written).unwrap();
        }
        vocabulary.enable("2", false);
        vocabulary.put(vocabulary.id("2"), "too", "II").unwrap();
        // The same phrase as before is not a duplicate of itself.
        vocabulary.put(vocabulary.id("II"), "Too", "II").unwrap();
        let entries = vocabulary.entries().clone();
        let written: Vec<_> = entries.iter().map(|entry| &*entry.written).collect();
        assert_eq!(written, ["Tauri", "II", "1"]);
        assert_eq!(vocabulary.apply("one two too tauri"), "1 two too Tauri");

        let taken =
            |phrase| format!("“{phrase}” is already in the vocabulary. Edit that entry instead.");
        for (id, spoken, new, message) in [
            (None, "x", " ", "Enter what RYM should write.".to_owned()),
            (
                None,
                "",
                "👍",
                "Enter at least one letter or digit for RYM to hear.".into(),
            ),
            (None, "TOO", "also", taken("Too")),
            (None, "tauri", "tower", taken("Tauri")),
            (vocabulary.id("1"), "", "TAURI", taken("Tauri")),
        ] {
            assert_eq!(vocabulary.put(id, spoken, new), Err(message));
        }
        assert_eq!(*vocabulary.entries(), entries);
        assert_eq!(*folder.load().entries(), entries);
    }

    #[test]
    fn a_change_that_cannot_be_saved_is_not_made() {
        let folder = Folder::new("full");
        let vocabulary = folder.load();
        vocabulary.put(None, "one", "1").unwrap();
        fs::remove_dir_all(&folder.0).unwrap();
        fs::write(&folder.0, "not a folder").unwrap();
        let failure = vocabulary.put(None, "two", "2").unwrap_err();
        fs::remove_file(&folder.0).unwrap();
        assert!(
            failure.starts_with("RYM could not save the vocabulary: "),
            "{failure}"
        );
        assert_eq!(vocabulary.apply("one two"), "1 two");
    }
}
