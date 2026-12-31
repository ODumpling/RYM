//! The menu bar item.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{AppHandle, Manager, Wry, include_image};

use crate::dictation::{self, Dictation};
use crate::show_settings;
use crate::status::Status;

struct Tray {
    icon: TrayIcon,
    status: MenuItem<Wry>,
    pause: MenuItem<Wry>,
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let item = |id, text, enabled, key| MenuItem::with_id(app, id, text, enabled, key);
    let status = item("status", "", false, None)?;
    let pause = item("pause", "Pause", false, None)?;
    let menu = Menu::with_items(
        app,
        &[
            &status,
            &PredefinedMenuItem::separator(app)?,
            &pause,
            &item("settings", "Settings…", true, Some("Cmd+,"))?,
            &PredefinedMenuItem::separator(app)?,
            &item("quit", "Quit RYM", true, Some("Cmd+Q"))?,
        ],
    )?;
    let icon = TrayIconBuilder::new()
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "pause" => {
                let paused = app.state::<Dictation>().status() == Status::Paused;
                dictation::pause(app, !paused);
            }
            "settings" => show_settings(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    let opener = icon.clone();
    icon.with_inner_tray_icon(move |inner| {
        let main = MainThreadMarker::new()?;
        let button = inner.ns_status_item()?.button(main)?;
        let opener = MenuOpener::new(main, opener);
        unsafe {
            button.setTarget(Some(&opener));
            button.setAction(Some(sel!(open:)));
        }
        // The button does not retain its target, and both last as long as the app.
        std::mem::forget(opener);
        Some(())
    })?;
    app.manage(Tray {
        icon,
        status,
        pause,
    });
    Ok(())
}

define_class!(
    /// Opens the menu for VoiceOver and other accessibility presses. Tauri opens it only for a
    /// mouse, whose clicks do not reach the button.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = TrayIcon]
    struct MenuOpener;

    impl MenuOpener {
        #[unsafe(method(open:))]
        fn open(&self, _: Option<&AnyObject>) {
            let _ = self.ivars().show_menu();
        }
    }
);

impl MenuOpener {
    fn new(main: MainThreadMarker, icon: TrayIcon) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(icon);
        unsafe { msg_send![super(this), init] }
    }
}

pub fn show(app: &AppHandle, status: &Status) {
    let (icon, text) = face(status);
    let can_pause = !matches!(
        status,
        Status::SetupRequired { .. } | Status::RelaunchRequired | Status::Starting
    );
    let action = match status {
        Status::Paused => "Resume",
        _ => "Pause",
    };
    let tray = app.state::<Tray>();
    let shown = tray
        .icon
        .set_icon_templated(Some(icon))
        .and_then(|()| tray.icon.set_tooltip(Some(format!("RYM: {text}"))))
        .and_then(|()| tray.status.set_text(text))
        .and_then(|()| tray.pause.set_text(action))
        .and_then(|()| tray.pause.set_enabled(can_pause));
    if let Err(error) = shown {
        eprintln!("cannot update the menu bar: {error}");
    }
}

/// Each state has its own shape, because macOS tints menu bar icons.
fn face(status: &Status) -> (Image<'static>, &'static str) {
    match status {
        Status::SetupRequired { .. } => (include_image!("icons/tray/setup.png"), "Setup required"),
        Status::RelaunchRequired => (include_image!("icons/tray/setup.png"), "Relaunch required"),
        Status::Starting => (include_image!("icons/tray/setup.png"), "Starting…"),
        Status::Ready => (include_image!("icons/tray/ready.png"), "Ready"),
        Status::Recording => (include_image!("icons/tray/recording.png"), "Recording"),
        Status::Processing => (include_image!("icons/tray/processing.png"), "Processing"),
        Status::Paused => (include_image!("icons/tray/paused.png"), "Paused"),
        Status::Error { .. } => (include_image!("icons/tray/error.png"), "A dictation failed"),
    }
}
