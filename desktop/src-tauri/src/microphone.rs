//! Which microphone RYM records from.

use std::sync::{Mutex, MutexGuard};

pub use rym::audio::InputDevice as Input;
use rym::audio::{default_input_name, inputs, watch_inputs};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::store::Store;
use crate::tray;

/// The name of the settings file.
const NAME: &str = "microphone";

pub struct Microphones {
    store: Store,
    chosen: Mutex<Option<Input>>,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    chosen: Option<Input>,
}

/// What the menu bar says about microphones.
#[derive(PartialEq, Eq)]
pub struct Choices {
    pub inputs: Vec<Input>,
    /// The name of the default input of macOS.
    pub default: Option<String>,
    /// `None` follows macOS. It is not in `inputs` while it is disconnected.
    pub chosen: Option<Input>,
}

impl Microphones {
    pub fn load(store: &Store) -> Self {
        let Saved { chosen } = store.load(NAME);
        Self {
            store: store.clone(),
            chosen: Mutex::new(chosen),
        }
    }

    fn chosen(&self) -> MutexGuard<'_, Option<Input>> {
        self.chosen.lock().unwrap()
    }
}

/// The ID of the input that the next take records, and a meeting at once, or `None` for the default one.
pub fn chosen(app: &AppHandle) -> Option<String> {
    let chosen = app.state::<Microphones>().chosen().clone();
    chosen.map(|input| input.id)
}

pub fn choices(app: &AppHandle) -> Choices {
    Choices {
        inputs: inputs(),
        default: default_input_name(),
        chosen: app.state::<Microphones>().chosen().clone(),
    }
}

/// Without an ID, RYM follows macOS. A take that runs goes on with its input, and a meeting changes over.
pub fn select(app: &AppHandle, id: Option<&str>) {
    let Choices { inputs, chosen, .. } = choices(app);
    let mut known = inputs.into_iter().chain(chosen);
    let chosen = id.and_then(|id| known.find(|input| input.id == id));
    // The input can be gone since the menu opened.
    if chosen.is_some() || id.is_none() {
        let microphones = app.state::<Microphones>();
        let saved = Saved { chosen };
        if let Err(error) = microphones.store.save(NAME, &saved) {
            eprintln!("{error:#}");
        }
        *microphones.chosen() = saved.chosen;
    }
    publish(app);
}

/// Keeps the menu bar up to date. Call it after `tray::create`.
pub fn watch(app: &AppHandle) {
    let handle = app.clone();
    if let Err(error) = watch_inputs(move || publish(&handle)) {
        eprintln!("cannot watch the microphones: {error:#}");
    }
    publish(app);
}

/// Shows the inputs at the time the main thread gets to it, so the last change always wins.
fn publish(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || tray::show_microphones(&handle, choices(&handle)));
}
