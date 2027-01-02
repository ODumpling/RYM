//! Saves finished dictations, if the user wants that.

mod database;

use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Error, Result};
use rym::engine::{Event, TakeId};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use self::database::{Database, Entry};
use crate::store::Store;

/// The name of the settings file, and of the event with the new [`View`] for every window.
const NAME: &str = "history";

pub struct History {
    shared: Arc<Shared>,
    takes: Mutex<Takes>,
}

/// What the commands and the writer share.
struct Shared {
    store: Store,
    current: Mutex<Current>,
    publish: Box<dyn Fn(View) + Send + Sync>,
}

struct Current {
    enabled: bool,
    database: Database,
    problem: Option<String>,
}

struct Takes {
    /// The take whose delivery has not ended.
    delivering: Option<(TakeId, Entry)>,
    /// `None` once the app is exiting.
    writer: Option<(Sender<Change>, JoinHandle<()>)>,
}

/// The writer makes one change at a time, in order. So a slow disk holds up nothing else, and a take
/// that ended before the user enabled or cleared the history does not turn up in it afterwards.
enum Change {
    /// Does nothing if the history is off.
    Save(Entry),
    Enable(bool),
    Delete(i64),
    Clear,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct View {
    enabled: bool,
    path: PathBuf,
    /// Whether there is something to search and delete.
    saved: bool,
    problem: Option<String>,
}

pub fn create(app: &AppHandle) -> Result<()> {
    let store = app.state::<Store>().inner().clone();
    let path = rym::data_dir()?.join("history.sqlite3");
    let handle = app.clone();
    app.manage(History::new(store, path, move |view| {
        let _ = handle.emit(NAME, view);
    }));
    Ok(())
}

impl History {
    fn new(store: Store, path: PathBuf, publish: impl Fn(View) + Send + Sync + 'static) -> Self {
        let Saved { enabled } = store.load(NAME);
        let shared = Arc::new(Shared {
            store,
            current: Mutex::new(Current {
                enabled,
                database: Database::new(path),
                problem: None,
            }),
            publish: Box::new(publish),
        });
        let (sender, changes) = channel();
        let writing = shared.clone();
        let thread = thread::spawn(move || {
            for change in changes {
                writing.make(change);
            }
        });
        Self {
            shared,
            takes: Mutex::new(Takes {
                delivering: None,
                writer: Some((sender, thread)),
            }),
        }
    }

    /// Saves a take when its delivery ends, whether or not the text arrived. Never waits for the
    /// disk.
    pub fn on(&self, event: &Event) {
        let mut takes = self.takes.lock().unwrap();
        match event {
            Event::Transcribed {
                take, text, heard, ..
            } => {
                let entry = Entry {
                    time: now(),
                    text: text.clone(),
                    original: (heard != text).then(|| heard.clone()),
                };
                takes.delivering = Some((*take, entry));
            }
            Event::Formatted { take, text, .. } => {
                if let Some((delivering, entry)) = &mut takes.delivering
                    && delivering == take
                {
                    let transcript = std::mem::replace(&mut entry.text, text.clone());
                    let heard = entry.original.take().unwrap_or(transcript);
                    entry.original = (heard != *text).then_some(heard);
                }
            }
            Event::Delivered { take, .. } | Event::Failed { take, .. } => {
                let ended = takes
                    .delivering
                    .take_if(|(delivering, _)| delivering == take);
                if let (Some((_, entry)), Some((writer, _))) = (ended, &takes.writer) {
                    let _ = writer.send(Change::Save(entry));
                }
            }
            // Nothing is left of it.
            Event::Cancelled { take } | Event::NoSpeech { take } => {
                takes
                    .delivering
                    .take_if(|(delivering, _)| delivering == take);
            }
            _ => {}
        }
    }

    fn send(&self, change: Change) {
        if let Some((writer, _)) = &self.takes.lock().unwrap().writer {
            let _ = writer.send(change);
        }
    }

    /// Finishes writing before the app exits.
    pub fn release(&self) {
        let writer = self.takes.lock().unwrap().writer.take();
        if let Some((sender, thread)) = writer {
            drop(sender);
            let _ = thread.join();
        }
        self.shared.current().database.close();
    }
}

impl Shared {
    fn current(&self) -> MutexGuard<'_, Current> {
        self.current.lock().unwrap()
    }

    /// Makes the change and tells the windows about it, or why it failed.
    fn make(&self, change: Change) {
        let mut current = self.current();
        let (failure, made) = match change {
            Change::Save(_) if !current.enabled => return,
            Change::Save(entry) => (
                "RYM could not save the last dictation",
                current.database.insert(&entry),
            ),
            Change::Enable(enabled) => {
                let saved = self.store.save(NAME, &Saved { enabled });
                if saved.is_ok() {
                    current.enabled = enabled;
                }
                ("RYM could not change this setting", saved)
            }
            Change::Delete(time) => (
                "RYM could not delete the dictation",
                current.database.delete(time),
            ),
            Change::Clear => ("RYM could not clear the history", current.database.clear()),
        };
        current.problem = made
            .err()
            .map(|error| format!("{failure}: {}.", reason(&error)));
        if let Some(problem) = &current.problem {
            eprintln!("{problem}");
        }
        (self.publish)(current.view());
    }
}

impl Current {
    fn view(&self) -> View {
        View {
            enabled: self.enabled,
            path: self.database.path().into(),
            saved: self.database.exists(),
            problem: self.problem.clone(),
        }
    }
}

// These two can wait for the disk, so they do not run on the main thread.

#[tauri::command(async)]
pub fn history(history: State<History>) -> View {
    history.shared.current().view()
}

/// The newest dictations with these words, or the newest of all without words.
#[tauri::command(async)]
pub fn search_history(
    history: State<History>,
    query: &str,
    limit: u32,
) -> Result<Vec<Entry>, String> {
    let found = history.shared.current().database.search(query, limit);
    found.map_err(|error| format!("RYM could not read the history: {}.", reason(&error)))
}

#[tauri::command]
pub fn enable_history(history: State<History>, enabled: bool) {
    history.send(Change::Enable(enabled));
}

#[tauri::command]
pub fn delete_dictation(history: State<History>, time: i64) {
    history.send(Change::Delete(time));
}

/// Deletes every dictation, if the user confirms it.
#[tauri::command]
pub fn clear_history(window: WebviewWindow) {
    let app = window.app_handle().clone();
    app.dialog()
        .message("RYM deletes every saved dictation. You cannot undo this.")
        .title("Clear the history?")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Clear History".into(),
            "Cancel".into(),
        ))
        .parent(&window)
        .show(move |confirmed| {
            if confirmed {
                app.state::<History>().send(Change::Clear);
            }
        });
}

/// The source of an SQLite error only repeats it.
fn reason(error: &Error) -> String {
    match error.downcast_ref::<rusqlite::Error>() {
        Some(error) => error.to_string(),
        None => format!("{error:#}"),
    }
}

fn now() -> i64 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    time.map_or(0, |time| time.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::sync::mpsc::{Receiver, Sender};
    use std::time::Duration;

    use anyhow::{anyhow, bail};
    use rym::audio::Clip;
    use rym::engine::{Engine, Stage};
    use rym::mode::Mode;
    use rym::paste::{Delivery, Skipped};

    use super::*;

    /// A temporary data folder with a history in it.
    struct Data {
        dir: PathBuf,
        history: History,
        views: Receiver<View>,
    }

    impl Data {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("rym-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let (history, views) = open(&dir);
            Self {
                dir,
                history,
                views,
            }
        }

        fn restart(&mut self) {
            self.history.release();
            (self.history, self.views) = open(&self.dir);
        }

        /// Makes the change and returns the view after it. No earlier change may be waiting.
        fn change(&self, change: Change) -> View {
            while self.views.try_recv().is_ok() {}
            self.history.send(change);
            self.views.recv_timeout(Duration::from_secs(5)).unwrap()
        }

        fn delete_newest(&self) {
            let entries = self.history.shared.current().database.search("", 1);
            self.change(Change::Delete(entries.unwrap()[0].time));
        }

        /// Runs one take per text through a real engine, and returns the events that end them.
        fn dictate(&self, texts: &[&str], delivery: fn() -> Result<Delivery>) -> Vec<Event> {
            let (engine, events, script) = engine(delivery);
            let mut ends = Vec::new();
            for text in texts {
                script.send(text.to_string()).unwrap();
                engine.start();
                engine.stop();
                loop {
                    let event = events.recv_timeout(Duration::from_secs(5)).unwrap();
                    self.history.on(&event);
                    if matches!(
                        event,
                        Event::NoSpeech { .. } | Event::Delivered { .. } | Event::Failed { .. }
                    ) {
                        ends.push(event);
                        break;
                    }
                }
            }
            ends
        }

        fn found(&self, query: &str) -> Vec<String> {
            let entries = self.history.shared.current().database.search(query, 10);
            entries
                .unwrap()
                .into_iter()
                .map(|entry| entry.text)
                .collect()
        }

        fn files(&self) -> Vec<String> {
            let mut names: Vec<_> = fs::read_dir(&self.dir)
                .unwrap()
                .map(|file| file.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    fn open(dir: &Path) -> (History, Receiver<View>) {
        let (sender, views) = channel();
        let publish = move |view| drop(sender.send(view));
        (
            History::new(
                Store::new(dir.join("settings")),
                dir.join("history.sqlite3"),
                publish,
            ),
            views,
        )
    }

    impl Drop for Data {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    /// Hears one text from the sender in each take.
    fn engine(delivery: fn() -> Result<Delivery>) -> (Engine, Receiver<Event>, Sender<String>) {
        let clip = Clip::from_interleaved(&[0.0; 1600], 1, Clip::RATE).unwrap();
        let (script, texts) = channel();
        let transcribe = move |_: &Clip| Ok(texts.recv()?);
        let (engine, events) = Engine::new(Box::new(clip), transcribe, move || {
            move |_: &str| delivery()
        });
        (engine, events, script)
    }

    fn confirmed() -> Result<Delivery> {
        Ok(Delivery::Confirmed)
    }

    /// Whether any file of the history still has `word`. FTS5 leaves out the start of a word that
    /// it shares with the one before, so this looks for the end.
    fn on_disk(data: &Data, word: &str) -> bool {
        let end = &word.as_bytes()[word.len() - 5..];
        data.files().iter().any(|name| {
            let path = data.dir.join(name);
            path.is_file() && fs::read(path).unwrap().windows(5).any(|bytes| bytes == end)
        })
    }

    #[test]
    fn leaves_nothing_on_disk_until_it_is_enabled() {
        let data = Data::new("history-off");
        assert_eq!(data.dictate(&["a private thought"], confirmed).len(), 1);
        assert!(data.found("").is_empty());
        data.change(Change::Delete(1));
        data.change(Change::Clear);
        data.history.release();
        assert!(data.files().is_empty());
    }

    #[test]
    fn keeps_each_finished_text_whether_or_not_it_arrived() {
        let mut data = Data::new("history-on");
        data.change(Change::Enable(true));
        data.dictate(&["pasted", "", "also pasted"], confirmed);
        data.dictate(&["maybe"], || Ok(Delivery::Unconfirmed));
        data.dictate(&["skipped"], || {
            Ok(Delivery::Skipped(Skipped::FocusChanged))
        });
        data.dictate(&["failed"], || bail!("no paste"));

        let (engine, events, _script) = engine(confirmed);
        engine.start();
        engine.cancel();
        drop(engine);
        events.iter().for_each(|event| data.history.on(&event));
        // The app exits just before the paste.
        let take = TakeId(9);
        data.history.on(&Event::Transcribed {
            take,
            text: "cancelled".into(),
            heard: "cancelled".into(),
            mode: Mode::Plain,
            latency: Duration::ZERO,
        });
        data.history.on(&Event::Cancelled { take });

        data.restart();
        let all = ["failed", "skipped", "maybe", "also pasted", "pasted"];
        assert_eq!(data.found(""), all);
        let file = fs::metadata(data.dir.join("history.sqlite3")).unwrap();
        assert_eq!(file.permissions().mode() & 0o777, 0o600);

        data.change(Change::Enable(false));
        data.dictate(&["after it was turned off"], confirmed);
        data.restart();
        assert_eq!(data.found(""), all);
        data.delete_newest();
        assert_eq!(data.found(""), all[1..]);
    }

    #[test]
    fn keeps_what_was_heard_if_the_text_is_not_the_same_also_in_an_older_file() {
        let mut data = Data::new("history-formatted");
        data.change(Change::Enable(true));
        data.dictate(&["plain"], confirmed);
        // A file from before there were modes.
        let path = data.dir.join("history.sqlite3");
        data.history.release();
        let file = rusqlite::Connection::open(&path).unwrap();
        file.execute_batch("DROP TABLE originals").unwrap();
        drop(file);
        data.restart();

        let take = |number, heard: &str, said: &str, formatted: Option<&str>, end| {
            let (take, latency) = (TakeId(number), Duration::ZERO);
            data.history.on(&Event::Transcribed {
                take,
                text: said.into(),
                heard: heard.into(),
                mode: Mode::Plain,
                latency,
            });
            data.history.on(&Event::Formatting {
                take,
                place: rym::context::Place::Local,
                context: Default::default(),
            });
            if let Some(text) = formatted {
                let text = text.into();
                data.history.on(&Event::Formatted {
                    take,
                    text,
                    latency,
                });
            }
            data.history.on(&end);
        };
        let delivered = |take| Event::Delivered {
            take: TakeId(take),
            delivery: Delivery::Confirmed,
            latency: Duration::ZERO,
        };
        take(1, "said", "said", Some("written"), delivered(1));
        take(2, "same", "same", Some("same"), delivered(2));
        take(5, "github", "GitHub", None, delivered(5));
        take(6, "rym", "RYM", Some("Dear RYM"), delivered(6));
        take(7, "bob", "Bob", Some("bob"), delivered(7));
        let failed = Event::Failed {
            take: TakeId(3),
            stage: Stage::Formatting,
            error: anyhow!("no model"),
        };
        take(3, "not formatted", "not formatted", None, failed);
        take(
            4,
            "stopped",
            "stopped",
            None,
            Event::Cancelled { take: TakeId(4) },
        );
        take(8, "um", "um", None, Event::NoSpeech { take: TakeId(8) });
        assert!(data.history.takes.lock().unwrap().delivering.is_none());

        data.restart();
        let entries = data.history.shared.current().database.search("", 10);
        let entries: Vec<_> = entries.unwrap();
        let texts = entries.iter().map(|e| (&*e.text, e.original.as_deref()));
        assert_eq!(
            texts.collect::<Vec<_>>(),
            [
                ("not formatted", None),
                ("bob", None),
                ("Dear RYM", Some("rym")),
                ("GitHub", Some("github")),
                ("same", None),
                ("written", Some("said")),
                ("plain", None)
            ]
        );
    }

    #[test]
    fn finds_words_by_their_start() {
        let data = Data::new("history-search");
        data.change(Change::Enable(true));
        let texts = [
            "Don't move the meeting.",
            "Call Ren\u{e9} AND the caf\u{e9}",
            "Meet at 9:30",
        ];
        data.dictate(&texts, confirmed);
        data.history.release();
        for (query, found) in [
            ("meet", vec![texts[2], texts[0]]),
            ("MEETING move", vec![texts[0]]),
            ("don't", vec![texts[0]]),
            ("  cafe rene ", vec![texts[1]]),
            ("9:30", vec![texts[2]]),
            // Not the syntax of FTS5.
            ("call AND", vec![texts[1]]),
            ("meet OR call", vec![]),
            ("\"meet at\"", vec![texts[2]]),
            ("eeting", vec![]),
            ("*", vec![]),
            ("text:meet", vec![]),
            ("  ", vec![texts[2], texts[1], texts[0]]),
        ] {
            assert_eq!(data.found(query), found, "{query:?}");
        }
        let newest = data.history.shared.current().database.search("", 2);
        assert_eq!(newest.unwrap().len(), 2);
    }

    #[test]
    fn deleted_text_is_gone_from_the_files_and_stays_gone() {
        let mut data = Data::new("history-delete");
        data.change(Change::Enable(true));
        let words = |number: usize| format!("alpha{number:05} omega{number:05}");
        let time = |number: usize| 1 + number as i64;
        {
            let database = &mut data.history.shared.current().database;
            for number in 0..500 {
                let text = words(number);
                let time = time(number);
                let original = Some(format!("original{number:05}"));
                let entry = Entry {
                    time,
                    text,
                    original,
                };
                database.insert(&entry).unwrap();
            }
        }
        assert!(on_disk(&data, "omega00250"));
        for number in (0..500).step_by(50) {
            data.change(Change::Delete(time(number)));
        }
        data.restart();
        for number in 0..500 {
            let kept = number % 50 != 0;
            let word = format!("omega{number:05}");
            assert_eq!(data.found(&word).len(), usize::from(kept), "{word}");
            assert_eq!(on_disk(&data, &word), kept, "{word}");
            let word = format!("original{number:05}");
            assert_eq!(on_disk(&data, &word), kept, "{word}");
        }

        data.change(Change::Clear);
        assert!(data.found("omega").is_empty());
        assert_eq!(data.files(), ["settings"]);
        data.restart();
        assert!(data.found("").is_empty());

        // The last entry takes the file with it.
        data.dictate(&["one more"], confirmed);
        data.views.recv().unwrap();
        data.delete_newest();
        assert_eq!(data.files(), ["settings"]);
    }

    #[test]
    fn a_failed_write_does_not_prevent_the_delivery() {
        let data = Data::new("history-broken");
        data.change(Change::Enable(true));
        let path = data.dir.join("history.sqlite3");
        fs::write(&path, "this is not a database, but it is long enough").unwrap();
        let ends = data.dictate(&["one", "two"], confirmed);
        assert!(ends.iter().all(|end| matches!(
            end,
            Event::Delivered {
                delivery: Delivery::Confirmed,
                ..
            }
        )));
        let problem = data.views.recv().unwrap().problem.unwrap();
        assert_eq!(
            problem,
            "RYM could not save the last dictation: file is not a database."
        );
        assert!(data.views.recv().unwrap().problem.is_some());

        // The way out of a broken file.
        assert_eq!(data.change(Change::Clear).problem, None);
        data.dictate(&["three"], confirmed);
        assert_eq!(data.views.recv().unwrap().problem, None);
        assert_eq!(data.found(""), ["three"]);
    }

    #[test]
    fn a_slow_disk_does_not_delay_the_next_take() {
        let data = Data::new("history-slow");
        data.change(Change::Enable(true));
        let writing = data.history.shared.current();
        assert_eq!(data.dictate(&["one", "two"], confirmed).len(), 2);
        drop(writing);
        data.history.release();
        assert_eq!(data.found(""), ["two", "one"]);
    }

    #[test]
    fn a_take_that_ended_before_a_change_does_not_outlive_it() {
        let mut data = Data::new("history-order");
        for (first, last) in [
            (Change::Enable(false), Change::Enable(true)),
            (Change::Enable(true), Change::Clear),
        ] {
            data.change(first);
            // The writer has not come to the take yet.
            let writing = data.history.shared.current();
            data.dictate(&["before"], confirmed);
            data.history.send(last);
            drop(writing);
            data.dictate(&["after"], confirmed);
            data.restart();
            assert_eq!(data.found(""), ["after"]);
            data.change(Change::Clear);
        }
    }
}
