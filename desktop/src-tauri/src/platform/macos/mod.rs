//! macOS, with AppKit.

use std::io;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use core_foundation::runloop::{CFRunLoop, kCFRunLoopDefaultMode};
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use tauri::image::Image;
use tauri::tray::TrayIcon;
use tauri::{ActivationPolicy, App, AppHandle, Builder, RunEvent, WebviewWindow, Wry};

pub mod files;
pub mod front;
pub mod http;
pub mod keychain;
pub mod panel;
pub mod permissions;
pub mod sheet;
mod tray;

pub use self::tray::finish_tray;

/// RYM can replace its own bundle.
pub const CAN_UPDATE: bool = true;

/// The bundle identifiers of Teams and of Slack, whose calls RYM can record by itself.
pub const CALL_APPS: [&[&str]; 2] = [
    &["com.microsoft.teams2", "com.microsoft.teams"],
    &["com.tinyspeck.slackmacgap"],
];

pub fn prepare(builder: Builder<Wry>) -> Builder<Wry> {
    // Without a window at launch, the activation would wait for the overlay and take the keyboard.
    builder.activate_ignoring_other_apps(false)
}

/// Not in `setup`, which is after the launch: an app with a Dock icon can take the keyboard then.
pub fn launched(app: &mut App) {
    app.set_activation_policy(ActivationPolicy::Accessory);
}

/// Whether the user opened the app that runs already.
pub fn is_reopen(event: &RunEvent) -> bool {
    matches!(event, RunEvent::Reopen { .. })
}

/// macOS opens no second app, and sends the first one a `Reopen`.
pub fn wake(_: &Path) -> io::Result<()> {
    Ok(())
}

/// See [`wake`].
pub fn on_second_launch(_: &Path, _: impl Fn() + Send + 'static) -> Result<()> {
    Ok(())
}

/// Brings a window to the front. Call it on the main thread.
pub fn show(window: &WebviewWindow) -> Result<()> {
    // Not `set_focus`, which does nothing while the window still leaves the Dock.
    window.show()?;
    let main = MainThreadMarker::new().context("not on the main thread")?;
    #[allow(deprecated)] // The new `activate` waits for the other app to give way.
    NSApplication::sharedApplication(main).activateIgnoringOtherApps(true);
    Ok(())
}

/// Lets time pass on the main thread while the engine ends. It keeps the run loop going, because a
/// delivery needs it.
pub fn wait(time: Duration) {
    CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, time, true);
}

/// Lets other threads go first from now on.
pub fn step_back() {
    // SAFETY: it takes no pointers.
    unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0) };
}

/// macOS colors the icon to fit the menu bar.
pub fn set_tray_icon(_: &AppHandle, tray: &TrayIcon, icon: Image<'static>) -> tauri::Result<()> {
    tray.set_icon_templated(Some(icon))
}
