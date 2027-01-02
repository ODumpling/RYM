//! Shows what RYM hears and does, over every app, without taking the keyboard.
//!
//! The engine's events change [`Takes`]. The page draws the view and reports its size, and only
//! then does the panel show it, so that the panel never shows what the page drew before.

mod keys;
mod takes;

use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use dispatch2::MainThreadBound;
use objc2::MainThreadMarker;
use rym::engine::{Event, TakeId};
use rym::paste;
use serde::Serialize;
use tauri::utils::config::{BackgroundThrottlingPolicy, Color};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

use crate::modes::Modes;
use crate::panel::{self, Panel, Place};

use self::keys::{Key, Keys};
use self::takes::{Takes, View};

/// The window, and the event it gets with each new [`Shown`].
const OVERLAY: &str = "overlay";

/// How long a brief notice stays, at least.
const BRIEF: Duration = Duration::from_secs(8);
/// How long it stays after the mouse last moved on it.
const STAY: Duration = Duration::from_secs(3);
/// The page fades out in a little less.
const FADE: Duration = Duration::from_millis(200);

pub struct Overlay {
    takes: Mutex<Takes>,
    shown: Mutex<Shown>,
    keys: Mutex<Keys>,
    panel: MainThreadBound<Panel>,
}

/// The view on the page.
#[derive(Clone, Serialize)]
pub struct Shown {
    /// Counts the views, so that a late answer about an earlier one is ignored.
    id: u64,
    take: Option<u64>,
    view: View,
    /// The name of the mode during a recording, if there is more than one.
    mode: Option<String>,
    /// The width of the screen, for a theme that uses all of it. The page needs it before the panel
    /// has that size.
    room: f64,
    /// Those that work now.
    keys: Vec<Key>,
}

#[derive(Serialize)]
pub struct Sound {
    seconds: f32,
    peak: f32,
}

/// Call it on the main thread.
pub fn create(app: &AppHandle) -> Result<()> {
    let main = MainThreadMarker::new().context("not on the main thread")?;
    let page = WebviewUrl::App("overlay.html".into());
    let window = WebviewWindowBuilder::new(app, OVERLAY, page)
        .visible(false)
        .focused(false)
        .accept_first_mouse(true)
        .background_color(Color(0, 0, 0, 0))
        // macOS suspends a page that nobody has seen for some minutes.
        .background_throttling(BackgroundThrottlingPolicy::Disabled)
        .build()?;
    let panel = Panel::adopt(&window, "RYM Dictation", Place::Bottom, main)?;
    let handle = app.clone();
    let keys = Keys::new(move |key| {
        let take = handle.state::<Overlay>().shown().take;
        match (key, take) {
            (Key::Copy, Some(take)) => overlay_copy(handle.clone(), take),
            (Key::Dismiss, Some(take)) => overlay_dismiss(handle.clone(), take),
            (_, None) => {}
        }
    })?;
    app.manage(Overlay {
        takes: Mutex::default(),
        shown: Mutex::new(Shown {
            id: 0,
            take: None,
            view: View::Hidden,
            mode: None,
            room: 0.0,
            keys: Vec::new(),
        }),
        keys: Mutex::new(keys),
        panel: MainThreadBound::new(panel, main),
    });
    Ok(())
}

pub fn on(app: &AppHandle, event: &Event) {
    app.state::<Overlay>().takes().on(event);
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || update(&handle));
}

/// Says that RYM could not record yet. Each call is a new notice, which stays its full time.
pub fn not_ready(app: &AppHandle) {
    app.state::<Overlay>().takes().not_ready();
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        handle.state::<Overlay>().shown().take = None;
        update(&handle);
    });
}

pub fn withdraw_not_ready(app: &AppHandle) {
    app.state::<Overlay>().takes().withdraw_not_ready();
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || update(&handle));
}

/// Shows the text of a take that still records. Does nothing after its end.
pub fn preview(app: &AppHandle, take: TakeId, stable: &str, provisional: String) {
    let overlay = app.state::<Overlay>();
    overlay.takes().preview(take, stable, provisional);
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || update(&handle));
}

#[tauri::command]
pub fn overlay(overlay: State<Overlay>) -> Shown {
    overlay.shown().clone()
}

/// The page has drawn the view `id` at this size.
#[tauri::command]
pub fn overlay_drawn(overlay: State<Overlay>, id: u64, width: f64, height: f64) {
    let shown = overlay.shown();
    if shown.id == id && shown.view != View::Hidden {
        let clickable = matches!(shown.view, View::Notice { .. });
        overlay.panel().show(width, height, clickable);
    }
}

/// How the recording goes, or nothing when it is over.
#[tauri::command]
pub fn overlay_sound(overlay: State<Overlay>) -> Option<Sound> {
    let takes = overlay.takes();
    let (since, level, _) = takes.recording()?;
    Some(Sound {
        seconds: since.elapsed().as_secs_f32(),
        peak: level.take_peak(),
    })
}

#[tauri::command]
pub fn overlay_copy(app: AppHandle, take: u64) {
    let copied = match app.state::<Overlay>().takes().text(TakeId(take)) {
        Some(text) => paste::copy(text),
        None => return,
    };
    match copied {
        Ok(()) => overlay_dismiss(app, take),
        Err(error) => eprintln!("{error:#}"),
    }
}

#[tauri::command]
pub fn overlay_dismiss(app: AppHandle, take: u64) {
    app.state::<Overlay>().takes().dismiss(TakeId(take));
    update(&app);
}

/// Brings the page and the panel up to date with the takes. Runs on the main thread.
fn update(app: &AppHandle) {
    let overlay = app.state::<Overlay>();
    let (take, view, mode) = {
        let takes = overlay.takes();
        let modes = app.state::<Modes>();
        let mode = takes
            .recording()
            .and_then(|(.., mode)| modes.current().label(mode).map(str::to_owned));
        (takes.shown().map(|take| take.0), takes.view(), mode)
    };
    let shown = {
        let mut shown = overlay.shown();
        if shown.take == take && shown.view == view {
            return;
        }
        if shown.take != take {
            overlay.panel().aim();
        }
        let keys = overlay.keys.lock().unwrap().follow(&view);
        *shown = Shown {
            id: shown.id + 1,
            take,
            view,
            mode,
            room: overlay.panel().room(),
            keys,
        };
        shown.clone()
    };
    let _ = app.emit_to(OVERLAY, OVERLAY, &shown);
    match &shown.view {
        View::Hidden => {
            overlay.panel().let_clicks_through();
            hide(app, shown.id);
        }
        View::Notice {
            title,
            detail,
            can_copy,
            brief,
        } => {
            panel::announce(&keys::announcement(title, detail, &shown.keys));
            // Whoever listens to it may need longer to get at the text.
            if *brief && !(*can_copy && panel::voice_over()) {
                expire(app, shown.id, BRIEF);
            }
        }
        // VoiceOver would talk into the recording, and the rest passes too fast to read out.
        View::Recording { .. }
        | View::Transcribing { .. }
        | View::Formatting { .. }
        | View::Pasting => {}
    }
}

/// Takes the panel away once the page has faded out, unless there is a newer view than `id` by then.
fn hide(app: &AppHandle, id: u64) {
    let app = app.clone();
    thread::spawn(move || {
        thread::sleep(FADE);
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            let overlay = handle.state::<Overlay>();
            if overlay.shown().id == id {
                overlay.panel().hide();
            }
        });
    });
}

/// Ends the brief notice `id` after `time`, or later if the mouse moves on it. A mouse that only
/// happens to rest there does not count.
fn expire(app: &AppHandle, id: u64, time: Duration) {
    let app = app.clone();
    let mouse = panel::mouse();
    thread::spawn(move || {
        thread::sleep(time);
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            let overlay = handle.state::<Overlay>();
            if overlay.shown().id != id {
                return;
            }
            if panel::mouse() != mouse && overlay.panel().has_mouse() {
                return expire(&handle, id, STAY);
            }
            overlay.takes().expire();
            update(&handle);
        });
    });
}

impl Overlay {
    fn takes(&self) -> MutexGuard<'_, Takes> {
        self.takes.lock().unwrap()
    }

    fn shown(&self) -> MutexGuard<'_, Shown> {
        self.shown.lock().unwrap()
    }

    fn panel(&self) -> &Panel {
        let main = MainThreadMarker::new().expect("the overlay changes on the main thread");
        self.panel.get(main)
    }
}
