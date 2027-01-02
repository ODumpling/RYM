//! Linux, on a Wayland desktop that lets a tool read the focus and the clipboard: Hyprland, Sway and
//! others that have the protocols of wlroots.

use std::path::PathBuf;

pub mod audio;
pub mod devices;
#[path = "../unix/files.rs"]
pub mod files;
pub mod hotkey;
pub mod keys;
#[path = "../portable/matrix.rs"]
pub mod matrix;
pub mod paste;
pub(crate) mod pulse;
pub mod quiet;
#[path = "../portable/run_loop.rs"]
pub mod run_loop;
pub mod target;
pub(crate) mod wayland;

/// The clock that stands still while the computer sleeps.
pub fn nanos() -> u64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the pointer is valid, and every Linux has this clock.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
}

pub fn data_dir() -> Option<PathBuf> {
    // The specification says to ignore a relative path.
    let set = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let data = set.filter(|path| path.is_absolute());
    Some(
        data.or_else(|| Some(std::env::home_dir()?.join(".local/share")))?
            .join("rym"),
    )
}
