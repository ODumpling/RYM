//! The modes in the menu bar and in Settings: the built-in ones and the user's own.

use std::sync::{Mutex, MutexGuard};

use objc2_foundation::NSUUID;
use rym::context::{Access, Context, Place, Sources};
use rym::mode::{Clean, CustomMode, Example, Mode, ModelChoice, Service};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use crate::apps;
use crate::store::Store;

/// The name of the settings file, and of the event with the new [`Current`] for every window.
const NAME: &str = "modes";

pub const PLAIN: &str = "plain";
pub const PLAIN_NAME: &str = "Plain";
pub const CLEAN: &str = "clean";
pub const CLEAN_NAME: &str = "Clean";
/// The ID and the name of each built-in mode. They are always there.
pub const BUILT_IN: [(&str, &str); 2] = [(PLAIN, PLAIN_NAME), (CLEAN, CLEAN_NAME)];

pub struct Modes {
    store: Store,
    current: Mutex<Current>,
}

/// Every ID and every name is there once, and `selected`, the default mode, is one of the IDs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Current {
    pub selected: String,
    /// The settings of the built-in mode Clean.
    pub clean: Clean,
    pub custom: Vec<CustomMode>,
}

/// The form in Settings.
#[derive(Deserialize)]
pub struct Draft {
    /// `None` for a new mode.
    id: Option<String>,
    name: String,
    prompt: String,
    examples: Vec<Example>,
    context: Sources<Access>,
    model: ModelChoice,
}

impl Default for Current {
    fn default() -> Self {
        Self {
            selected: PLAIN.into(),
            clean: Clean::default(),
            custom: Vec::new(),
        }
    }
}

impl Current {
    fn find(&self, id: &str) -> Option<&CustomMode> {
        self.custom.iter().find(|mode| mode.id == id)
    }

    /// `None` if the user deleted it.
    pub fn mode(&self, id: &str) -> Option<Mode> {
        match id {
            PLAIN => Some(Mode::Plain),
            CLEAN => Some(Mode::Clean(self.clean)),
            id => self.find(id).cloned().map(Mode::Custom),
        }
    }

    pub fn default_mode(&self) -> Mode {
        self.mode(&self.selected).unwrap_or_default()
    }

    /// The name to show for the mode of a take, or `None` for Plain if the user has no modes of their own.
    pub fn label<'a>(&self, mode: &'a Mode) -> Option<&'a str> {
        (*mode != Mode::Plain || !self.custom.is_empty()).then_some(name(mode))
    }

    /// What the mode may read at this moment. Nothing, if it was deleted.
    pub fn access(&self, id: &str) -> Sources<Access> {
        self.find(id).map(|mode| mode.context).unwrap_or_default()
    }

    /// Whether the user still agrees to send this to this service. The mode is from the start of a
    /// take, and they can have changed or deleted it since, or chosen another service.
    pub fn may_send(&self, service: Service, taken: &CustomMode, context: &Context) -> bool {
        self.find(&taken.id).is_some_and(|mode| {
            let mut access = mode.context;
            let mut allowed = mode.model == ModelChoice::Cloud(service);
            context.as_ref().map(|source, found| {
                allowed &= found.is_none() || access.get_mut(source).allows(Place::Remote(service));
            });
            allowed
        })
    }

    /// Whether a mode other than `except` has the name. Case does not count.
    fn has_name(&self, name: &str, except: Option<&str>) -> bool {
        let name = name.to_lowercase();
        let mut others = self
            .custom
            .iter()
            .filter(|mode| Some(mode.id.as_str()) != except);
        let mut built_in = BUILT_IN.iter();
        built_in.any(|(_, built_in)| built_in.to_lowercase() == name)
            || others.any(|mode| mode.name.to_lowercase() == name)
    }

    /// The name, with a number if a mode already has it.
    fn free_name(&self, name: &str) -> String {
        let numbered = (2..).map(|number| format!("{name} {number}"));
        std::iter::once(name.to_owned())
            .chain(numbered)
            .find(|name| !self.has_name(name, None))
            .unwrap()
    }

    /// Makes a file that was edited by hand usable, without losing a mode.
    fn repaired(self) -> Self {
        let mut repaired = Self {
            clean: self.clean,
            ..Self::default()
        };
        for mut mode in self.custom {
            if mode.id.is_empty() || repaired.mode(&mode.id).is_some() {
                mode.id = new_id();
            }
            let name = mode.name.trim();
            mode.name = repaired.free_name(if name.is_empty() { "Untitled" } else { name });
            repaired.custom.push(mode);
        }
        repaired.select(&self.selected);
        repaired
    }

    fn select(&mut self, id: &str) {
        // The menu can offer a mode that was just deleted.
        if self.mode(id).is_some() {
            self.selected = id.into();
        }
    }

    fn put(&mut self, draft: Draft) -> Result<(), String> {
        let name = draft.name.trim();
        if name.is_empty() {
            return Err("Give the mode a name.".into());
        }
        if self.has_name(name, draft.id.as_deref()) {
            return Err(format!(
                "Another mode is named {name}. Choose another name."
            ));
        }
        let blank = |text: &str| text.trim().is_empty();
        let mut examples = draft.examples;
        examples.retain(|example| !blank(&example.spoken) || !blank(&example.written));
        if examples
            .iter()
            .any(|example| blank(&example.spoken) || blank(&example.written))
        {
            return Err("Fill in both parts of each example, or remove it.".into());
        }
        let mode = match &draft.id {
            Some(id) => {
                let mode = self.custom.iter_mut().find(|mode| mode.id == *id);
                mode.ok_or("This mode was deleted.")?
            }
            None => {
                self.custom.push(CustomMode {
                    id: new_id(),
                    name: String::new(),
                    prompt: String::new(),
                    examples: Vec::new(),
                    context: Sources::default(),
                    model: ModelChoice::Off,
                });
                self.custom.last_mut().unwrap()
            }
        };
        mode.name = name.into();
        mode.prompt = draft.prompt;
        mode.examples = examples;
        // The form takes back every `Remote` when the user chooses another model, so what it has now
        // is for the service that it has now.
        mode.context = draft.context;
        mode.model = draft.model;
        if !matches!(mode.model, ModelChoice::Cloud(_)) {
            // Whoever comes back to the service is asked again.
            mode.context = mode.context.map(|_, access| local(access));
        }
        Ok(())
    }

    fn duplicate(&mut self, id: &str) {
        let Some(at) = self.custom.iter().position(|mode| mode.id == id) else {
            return;
        };
        let copy = CustomMode {
            id: new_id(),
            name: self.free_name(&format!("{} Copy", self.custom[at].name)),
            // The user agreed to the service for that mode only.
            context: self.custom[at].context.map(|_, access| local(access)),
            model: match self.custom[at].model {
                ModelChoice::Cloud(_) => ModelChoice::Off,
                model => model,
            },
            ..self.custom[at].clone()
        };
        self.custom.insert(at + 1, copy);
    }

    fn delete(&mut self, id: &str) {
        self.custom.retain(|mode| mode.id != id);
        if self.selected == id {
            self.selected = PLAIN.into();
        }
    }
}

pub fn name(mode: &Mode) -> &str {
    match mode {
        Mode::Plain => PLAIN_NAME,
        Mode::Clean(_) => CLEAN_NAME,
        Mode::Custom(mode) => &mode.name,
    }
}

/// Takes back the consent to send a source.
fn local(access: Access) -> Access {
    match access {
        Access::Remote => Access::Local,
        access => access,
    }
}

fn new_id() -> String {
    NSUUID::UUID().UUIDString().to_string()
}

impl Modes {
    pub fn load(store: &Store) -> Self {
        let saved: Current = store.load(NAME);
        let current = saved.clone().repaired();
        if current != saved
            && let Err(error) = store.save(NAME, &current)
        {
            eprintln!("{error:#}");
        }
        Self {
            store: store.clone(),
            current: Mutex::new(current),
        }
    }

    pub fn current(&self) -> MutexGuard<'_, Current> {
        self.current.lock().unwrap()
    }

    /// See [`Current::access`].
    pub fn access(&self, id: &str) -> Sources<Access> {
        self.current().access(id)
    }

    /// Saves the change, or keeps everything as it was and says why.
    fn change(
        &self,
        change: impl FnOnce(&mut Current) -> Result<(), String>,
    ) -> Result<Current, String> {
        let mut next = self.current().clone();
        change(&mut next)?;
        self.store
            .save(NAME, &next)
            .map_err(|error| format!("{error:#}"))?;
        *self.current() = next.clone();
        Ok(next)
    }
}

/// Call it on the main thread, which makes one change after the other. A take that starts meanwhile
/// does not wait for the disk.
fn change(
    app: &AppHandle,
    change: impl FnOnce(&mut Current) -> Result<(), String>,
) -> Result<(), String> {
    let current = app.state::<Modes>().change(change)?;
    apps::show(app);
    let _ = app.emit(NAME, current);
    Ok(())
}

/// Like `change`, for a change that only the disk can refuse.
fn change_or_tell(app: &AppHandle, make: impl FnOnce(&mut Current)) {
    let changed = change(app, |current| {
        make(current);
        Ok(())
    });
    if let Err(problem) = changed {
        eprintln!("{problem}");
        // The menu has already moved its check mark.
        apps::show(app);
        app.dialog()
            .message(problem)
            .title("RYM could not change the modes")
            .kind(MessageDialogKind::Error)
            .show(|_| {});
    }
}

pub fn select(app: &AppHandle, id: &str) {
    change_or_tell(app, |current| current.select(id));
}

#[tauri::command]
pub fn modes(modes: State<Modes>) -> Current {
    modes.current().clone()
}

#[tauri::command]
pub fn select_mode(app: AppHandle, id: &str) {
    select(&app, id);
}

#[tauri::command]
pub fn save_mode(app: AppHandle, draft: Draft) -> Result<(), String> {
    change(&app, |current| current.put(draft))
}

#[tauri::command]
pub fn save_clean(app: AppHandle, clean: Clean) {
    change_or_tell(&app, |current| current.clean = clean);
}

#[tauri::command]
pub fn duplicate_mode(app: AppHandle, id: &str) {
    change_or_tell(&app, |current| current.duplicate(id));
}

/// Deletes the mode, if the user confirms it.
#[tauri::command]
pub fn delete_mode(window: WebviewWindow, id: String) {
    let app = window.app_handle().clone();
    let Some(name) = app
        .state::<Modes>()
        .current()
        .find(&id)
        .map(|mode| mode.name.clone())
    else {
        return;
    };
    app.dialog()
        .message("RYM deletes its instructions and examples. You cannot undo this.")
        .title(format!("Delete the mode {name}?"))
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Delete Mode".into(),
            "Cancel".into(),
        ))
        .parent(&window)
        .show(move |confirmed| {
            if confirmed {
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || {
                    change_or_tell(&handle, |current| current.delete(&id));
                });
            }
        });
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use rym::audio::Clip;
    use rym::context::Excerpt;
    use rym::engine::{Engine, Event};
    use rym::format::Formatter;
    use rym::mode::{Structure, Styling, TextKind};
    use rym::paste::Delivery;
    use serde_json::{Value, json};

    use super::*;

    const LIMIT: Duration = Duration::from_secs(5);

    /// A temporary settings folder.
    struct Data(PathBuf);

    impl Data {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("rym-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn with(name: &str, file: Value) -> Self {
            let data = Self::new(name);
            fs::write(data.0.join("modes.json"), file.to_string()).unwrap();
            data
        }

        fn load(&self) -> Modes {
            Modes::load(&Store::new(self.0.clone()))
        }
    }

    impl Drop for Data {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn draft(name: &str) -> Draft {
        Draft {
            id: None,
            name: name.into(),
            prompt: format!("Write it as {name}."),
            examples: Vec::new(),
            context: Sources::default(),
            model: ModelChoice::Off,
        }
    }

    fn edit(id: &str, name: &str) -> Draft {
        Draft {
            id: Some(id.into()),
            ..draft(name)
        }
    }

    fn example(spoken: &str, written: &str) -> Example {
        Example {
            spoken: spoken.into(),
            written: written.into(),
        }
    }

    fn create(modes: &Modes, name: &str) -> String {
        let changed = modes.change(|current| current.put(draft(name))).unwrap();
        changed.custom.last().unwrap().id.clone()
    }

    fn change(modes: &Modes, make: impl FnOnce(&mut Current)) {
        let made = modes.change(|current| {
            make(current);
            Ok(())
        });
        made.unwrap();
    }

    fn names(modes: &Modes) -> Vec<String> {
        let current = modes.current();
        current
            .custom
            .iter()
            .map(|mode| mode.name.clone())
            .collect()
    }

    fn active_name(modes: &Modes) -> String {
        name(&modes.current().default_mode()).into()
    }

    #[test]
    fn settings_from_before_modes_start_with_plain_and_stay() {
        let data = Data::new("modes-upgrade");
        fs::write(data.0.join("dictation.json"), r#"{"paused":true}"#).unwrap();
        let modes = data.load();
        assert_eq!(modes.current().default_mode(), Mode::Plain);
        assert!(!data.0.join("modes.json").exists());
        create(&modes, "Email");
        let old = fs::read_to_string(data.0.join("dictation.json")).unwrap();
        assert_eq!(old, r#"{"paused":true}"#);
    }

    #[test]
    fn files_with_fewer_or_more_fields_keep_every_mode() {
        let data = Data::with(
            "modes-fields",
            json!({
                "selected": "b",
                "custom": [
                    {"id": "a", "name": "Old"},
                    {"id": "b", "name": "New", "prompt": "Be kind.", "provider": {"cloud": true}},
                ],
                "apps": {},
            }),
        );
        let modes = data.load();
        assert_eq!(names(&modes), ["Old", "New"]);
        assert_eq!(active_name(&modes), "New");
        assert_eq!(modes.current().custom[1].prompt, "Be kind.");
        let current = modes.current().custom.clone();
        assert!(current.iter().all(|mode| mode.model == ModelChoice::Off));
        let off = Sources::default();
        assert_eq!(
            (off.selected_text, off.clipboard),
            (Access::Off, Access::Off)
        );
        assert!(
            modes
                .current()
                .custom
                .iter()
                .all(|mode| mode.context == off)
        );
    }

    #[test]
    fn modes_and_the_selection_survive_a_restart_and_a_rename() {
        let data = Data::new("modes-restart");
        let modes = data.load();
        let id = create(&modes, " Email ");
        create(&modes, "Notes");
        let mut renamed = edit(&id, "Letter");
        renamed.examples = vec![example("hi bob", "Dear Bob,"), example(" ", "")];
        let renamed_context = Sources {
            selected_text: Access::Remote,
            clipboard: Access::Local,
        };
        renamed.context = renamed_context;
        renamed.model = ModelChoice::Cloud(Service::OpenAi);
        change(&modes, |current| current.select(&id));
        modes.change(|current| current.put(renamed)).unwrap();

        let modes = data.load();
        let current = modes.current().clone();
        assert_eq!(current.selected, id);
        assert_eq!(
            modes.current().default_mode(),
            Mode::Custom(CustomMode {
                id,
                name: "Letter".into(),
                prompt: "Write it as Letter.".into(),
                examples: vec![example("hi bob", "Dear Bob,")],
                context: renamed_context,
                model: ModelChoice::Cloud(Service::OpenAi),
            })
        );
        assert_eq!(names(&modes), ["Letter", "Notes"]);
    }

    #[test]
    fn each_name_is_there_once() {
        let data = Data::new("modes-names");
        let modes = data.load();
        let email = create(&modes, "Email");
        let notes = create(&modes, "Notes");
        for refused in [
            draft(" "),
            draft("plain"),
            draft(" clean"),
            draft(" EMAIL"),
            edit(&notes, "email"),
            edit("gone", "Other"),
        ] {
            assert!(modes.change(|current| current.put(refused)).is_err());
        }
        let mut half = draft("Half");
        half.examples = vec![example("said", " ")];
        assert!(modes.change(|current| current.put(half)).is_err());
        assert_eq!(names(&modes), ["Email", "Notes"]);
        // A new spelling of its own name.
        modes.change(|c| c.put(edit(&email, "email"))).unwrap();

        change(&modes, |current| current.duplicate(&email));
        change(&modes, |current| current.duplicate(&email));
        let copies = ["email", "email Copy 2", "email Copy", "Notes"];
        assert_eq!(names(&modes), copies);
        let current = modes.current();
        assert_eq!(current.custom[1].prompt, current.custom[0].prompt);
        assert_ne!(current.custom[1].id, current.custom[0].id);
    }

    #[test]
    fn consent_ends_with_the_switch_and_the_mode_and_is_not_copied() {
        let data = Data::new("modes-consent");
        let modes = data.load();
        let id = create(&modes, "Email");
        let remote = Sources {
            selected_text: Access::Remote,
            clipboard: Access::Off,
        };
        let mut allowed = edit(&id, "Email");
        allowed.context = remote;
        allowed.model = ModelChoice::Cloud(Service::Anthropic);
        modes.change(|current| current.put(allowed)).unwrap();
        change(&modes, |current| current.duplicate(&id));
        let copy = modes.current().custom[1].clone();
        assert_eq!(copy.context.selected_text, Access::Local);
        assert_eq!(copy.context.clipboard, Access::Off);
        assert_eq!(copy.model, ModelChoice::Off);

        assert_eq!(modes.access(&id), remote);
        modes.change(|c| c.put(edit(&id, "Email"))).unwrap();
        assert_eq!(modes.access(&id), Sources::default());

        for model in [ModelChoice::Off, ModelChoice::Local] {
            let mut local = edit(&id, "Email");
            (local.context, local.model) = (remote, model);
            modes.change(|current| current.put(local)).unwrap();
            assert_eq!(modes.access(&id).selected_text, Access::Local);
        }
        change(&modes, |current| current.delete(&copy.id));
        assert_eq!(modes.access(&copy.id), Sources::default());
    }

    /// Each service has only what the user allowed in the form while it was the chosen one.
    #[test]
    fn consent_for_one_service_does_not_count_for_another() {
        let data = Data::new("modes-services");
        let modes = data.load();
        let id = create(&modes, "Email");
        let both = |access| Sources {
            selected_text: access,
            clipboard: access,
        };
        let save = |service, access| {
            let mut draft = edit(&id, "Email");
            (draft.context, draft.model) = (both(access), ModelChoice::Cloud(service));
            modes.change(|current| current.put(draft)).unwrap();
            modes.current().custom[0].clone()
        };
        let nothing = Context::default();
        let found = || Some(Excerpt::new("text".into()));
        let text = Context {
            selected_text: found(),
            clipboard: None,
        };
        let taken = save(Service::Anthropic, Access::Remote);
        let may_send = |service, context| modes.current().may_send(service, &taken, context);
        assert!(may_send(Service::Anthropic, &text));
        assert!(!may_send(Service::OpenAi, &nothing));

        // The form has taken back both permissions.
        let switched = save(Service::OpenAi, Access::Local);
        assert_eq!(switched.context, both(Access::Local));
        assert!(!may_send(Service::Anthropic, &nothing));
        assert!(may_send(Service::OpenAi, &nothing) && !may_send(Service::OpenAi, &text));
    }

    #[test]
    fn a_mode_from_before_there_were_more_services_keeps_anthropic_and_its_consent() {
        let context = json!({"selected_text": "remote", "clipboard": "local"});
        let mode = |id: &str, model: &str| json!({"id": id, "name": id, "model": model, "context": context});
        let old = json!({"custom": [mode("a", "cloud"), mode("b", "local"), mode("c", "off")]});
        let data = Data::with("modes-cloud", old);
        let modes = data.load();
        let first = modes.current().custom[0].clone();
        assert_eq!(first.model, ModelChoice::Cloud(Service::Anthropic));
        assert_eq!(first.context.selected_text, Access::Remote);
        assert_eq!(first.context.clipboard, Access::Local);

        // What the window and the next start read.
        for service in [Service::OpenAi, Service::Google] {
            let mut draft = draft(&format!("{service:?}"));
            draft.model = ModelChoice::Cloud(service);
            modes.change(|current| current.put(draft)).unwrap();
        }
        let saved = fs::read_to_string(data.0.join("modes.json")).unwrap();
        let saved: Value = serde_json::from_str(&saved).unwrap();
        let models = saved["custom"].as_array().unwrap().iter();
        let models: Vec<_> = models.map(|mode| &mode["model"]).collect();
        assert_eq!(models, ["anthropic", "local", "off", "openai", "google"]);
        assert_eq!(*data.load().current(), *modes.current());
    }

    #[test]
    fn a_file_with_repeated_ids_and_names_is_repaired_once() {
        let data = Data::with(
            "modes-repair",
            json!({
                "selected": "a",
                "custom": [
                    {"id": "a", "name": "Email", "prompt": "1"},
                    {"id": "a", "name": "email", "prompt": "2"},
                    {"id": "plain", "name": "Plain", "prompt": "3"},
                    {"id": "", "name": "", "prompt": "4"},
                ],
            }),
        );
        let modes = data.load();
        assert_eq!(names(&modes), ["Email", "email 2", "Plain 2", "Untitled"]);
        assert_eq!(active_name(&modes), "Email");
        let repaired = modes.current().clone();
        let prompts: Vec<_> = repaired.custom.iter().map(|m| m.prompt.as_str()).collect();
        assert_eq!(prompts, ["1", "2", "3", "4"]);
        assert_eq!(*data.load().current(), repaired);
    }

    #[test]
    fn a_mode_of_the_user_that_was_named_clean_is_kept_next_to_the_built_in_one() {
        let data = Data::with(
            "modes-clean-name",
            json!({
                "selected": "a",
                "custom": [
                    {"id": "a", "name": "Clean", "prompt": "1"},
                    {"id": "clean", "name": "Tidy", "prompt": "2"},
                ],
            }),
        );
        let modes = data.load();
        assert_eq!(names(&modes), ["Clean 2", "Tidy"]);
        let current = modes.current().clone();
        let Mode::Custom(selected) = current.default_mode() else {
            panic!("the built-in mode took its place");
        };
        assert_eq!((&*selected.id, &*selected.prompt), ("a", "1"));
        assert_ne!(current.custom[1].id, CLEAN);
        assert_eq!(current.mode(CLEAN), Some(Mode::Clean(Clean::default())));
    }

    #[test]
    fn clean_keeps_its_settings_and_shows_its_name_without_other_modes() {
        let data = Data::new("modes-clean");
        let modes = data.load();
        let clean = Clean {
            styling: Styling::SemiCasual,
            structure: Structure::Lists,
            context: TextKind::Email,
        };
        change(&modes, |current| current.select(CLEAN));
        change(&modes, |current| current.clean = clean);
        let modes = data.load();
        let current = modes.current();
        assert_eq!(current.default_mode(), Mode::Clean(clean));
        assert_eq!(current.label(&Mode::Clean(clean)), Some("Clean"));
        assert_eq!(current.label(&Mode::Plain), None);
        drop(current);
        create(&modes, "Email");
        assert_eq!(modes.current().label(&Mode::Plain), Some("Plain"));

        // What the window reads and writes.
        let saved = fs::read_to_string(data.0.join("modes.json")).unwrap();
        let saved: Value = serde_json::from_str(&saved).unwrap();
        let expected = json!({"styling": "semiCasual", "structure": "lists", "context": "email"});
        assert_eq!(saved["clean"], expected);
    }

    #[test]
    fn plain_is_used_when_the_selected_mode_is_gone() {
        let missing = json!({"selected": "gone", "custom": [{"id": "a", "name": "Email"}]});
        let data = Data::with("modes-missing", missing);
        let modes = data.load();
        assert_eq!(modes.current().default_mode(), Mode::Plain);
        change(&modes, |current| current.select("gone"));
        assert_eq!(modes.current().selected, PLAIN);

        change(&modes, |current| current.select("a"));
        assert_eq!(active_name(&modes), "Email");
        change(&modes, |current| current.delete(PLAIN));
        assert_eq!(active_name(&modes), "Email");
        change(&modes, |current| current.delete("a"));
        assert_eq!(modes.current().default_mode(), Mode::Plain);
        assert_eq!(*data.load().current(), Current::default());
    }

    #[test]
    fn a_change_that_cannot_be_saved_is_not_made() {
        let data = Data::new("modes-disk");
        let modes = data.load();
        create(&modes, "Email");
        fs::remove_dir_all(&data.0).unwrap();
        fs::write(&data.0, "").unwrap();
        assert!(modes.change(|c| c.put(draft("Notes"))).is_err());
        assert_eq!(names(&modes), ["Email"]);
        fs::remove_file(&data.0).unwrap();
    }

    /// Runs three takes through a real engine. The second and third start while the first is
    /// transcribed, after its mode was edited and after it was deleted.
    #[test]
    fn a_take_keeps_the_mode_it_started_with() {
        let data = Data::new("modes-take");
        let modes = Arc::new(data.load());
        let id = create(&modes, "Email");
        change(&modes, |current| current.select(&id));

        let clip = Clip::from_interleaved(&[0.0; 1600], 1, Clip::RATE).unwrap();
        let (go, transcribed) = channel();
        let active = modes.clone();
        let (engine, events) = Engine::with_formatter(
            Box::new(clip),
            Formatter {
                mode: Box::new(move || active.current().default_mode()),
                ..Default::default()
            },
            move |_: &Clip| Ok(transcribed.recv()?),
            || |_: &str| Ok(Delivery::Confirmed),
        );
        let take = || {
            engine.start();
            loop {
                let event = events.recv_timeout(LIMIT).unwrap();
                if matches!(event, Event::Recording { .. }) {
                    break;
                }
            }
        };
        take();
        modes.change(|c| c.put(edit(&id, "Letter"))).unwrap();
        engine.stop();
        take();
        change(&modes, |current| current.delete(&id));
        engine.stop();
        take();
        engine.stop();
        for _ in 0..3 {
            go.send("text".to_owned()).unwrap();
        }
        let used: Vec<_> = std::iter::from_fn(|| events.recv_timeout(LIMIT).ok())
            .filter_map(|event| match event {
                Event::Transcribed { mode, .. } => Some(mode),
                _ => None,
            })
            .take(3)
            .map(|mode| match mode {
                Mode::Custom(mode) => mode.prompt,
                other => name(&other).into(),
            })
            .collect();
        assert_eq!(used, ["Write it as Email.", "Write it as Letter.", "Plain"]);
    }
}
