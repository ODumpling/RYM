//! Linux, with GTK, which Tauri uses there too.

use std::io;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use tauri::image::Image;
use tauri::tray::TrayIcon;
use tauri::{App, Builder, RunEvent, WebviewWindow, Wry};

pub mod files;
pub mod front;
pub mod http;
pub mod keychain;
pub mod overlay_keys;
pub mod panel;
pub mod permissions;
pub mod sheet;

/// A release for Linux has to be installed by hand.
pub const CAN_UPDATE: bool = false;

/// The programs of Teams and of Slack, whose calls RYM can record by itself. Microsoft has none for Linux,
/// but others do.
pub const CALL_APPS: [&[&str]; 2] = [&["teams-for-linux"], &["slack"]];

pub fn prepare(builder: Builder<Wry>) -> Builder<Wry> {
    builder
}

/// Ends RYM in the usual way when the session ends, so that it unmutes what it muted.
pub fn launched(app: &mut App) {
    let app = app.handle().clone();
    if let Err(error) = ctrlc::set_handler(move || app.exit(0)) {
        eprintln!("cannot notice the end of the session: {error}");
    }
}

/// Never on Linux, where a second launch connects to the socket.
pub fn is_reopen(_: &RunEvent) -> bool {
    false
}

fn socket(data_dir: &Path) -> PathBuf {
    data_dir.join("app.socket")
}

/// Has the app that runs already show itself.
pub fn wake(data_dir: &Path) -> io::Result<()> {
    UnixStream::connect(socket(data_dir)).map(drop)
}

/// Calls back each time that the user opens the app again. Only for the app that has the lock.
pub fn on_second_launch(data_dir: &Path, opened: impl Fn() + Send + 'static) -> Result<()> {
    let path = socket(data_dir);
    // It stays on the disk after RYM quits, and then `bind` fails.
    let _ = std::fs::remove_file(&path);
    let launches = UnixListener::bind(path).context("cannot notice a second launch")?;
    thread::spawn(move || {
        let launches = launches.incoming();
        launches.flatten().for_each(|_| opened());
    });
    Ok(())
}

pub fn show(window: &WebviewWindow) -> Result<()> {
    // Hyprland does not bring a window to the workspace in use, but it puts a new one there.
    if window.is_visible()? && !window.is_focused()? {
        window.hide()?;
    }
    window.show()?;
    window.set_focus()?;
    Ok(())
}

/// Lets time pass on the main thread while the engine ends. It needs nothing from that thread here.
pub fn wait(time: Duration) {
    thread::sleep(time);
}

/// Lets other threads go first from now on.
pub fn step_back() {
    const NICE: i32 = 10;
    // SAFETY: it takes no pointers. On Linux, 0 stands for this thread and not for its process.
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, NICE) };
}

/// The panel that shows the icon opens the menu by itself.
pub fn finish_tray(_: &TrayIcon) -> tauri::Result<()> {
    Ok(())
}

/// Linux does not color the icon to fit the panel that it is on, nor say what color that has. This gray
/// can be seen on a dark one and on a light one.
pub fn set_tray_icon(tray: &TrayIcon, black_icon: Image<'static>) -> tauri::Result<()> {
    const GRAY: u8 = 128;
    let mut pixels = black_icon.rgba().to_vec();
    for [red, green, blue, _] in pixels.as_chunks_mut().0 {
        (*red, *green, *blue) = (GRAY, GRAY, GRAY);
    }
    let icon = Image::new_owned(pixels, black_icon.width(), black_icon.height());
    tray.set_icon(Some(icon))
}
