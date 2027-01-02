//! Opens the main window, at a page or at a part of Settings.

use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager, State};

use crate::show_window;

/// Tells the window that there is a new [`Place`] to take.
const NAME: &str = "place";

/// These mirror `Place` in desktop/src/app/place.ts.
pub const HOME: &str = "home";
pub const MEETINGS: &str = "meetings";
pub const SETTINGS: &str = "settings";
pub const MEETING_SETTINGS: &str = "settings/meetings";
pub const LIBRARY: &str = "settings/library";
pub const SHARING: &str = "settings/sharing";
pub const UPDATES: &str = "settings/updates";

/// Where the window should go. It stays here until the window takes it, because a new one does not
/// listen yet.
#[derive(Default)]
pub struct Place(Mutex<Option<&'static str>>);

/// Leaves the window where it was. Call it on the main thread.
pub fn show(app: &AppHandle) {
    show_window(app, "settings");
}

/// Call it on the main thread.
pub fn open(app: &AppHandle, place: &'static str) {
    *app.state::<Place>().0.lock().unwrap() = Some(place);
    show(app);
    let _ = app.emit(NAME, ());
}

#[tauri::command]
pub fn place(place: State<Place>) -> Option<&'static str> {
    place.0.lock().unwrap().take()
}
