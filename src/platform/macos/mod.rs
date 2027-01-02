//! macOS, with its own frameworks.

use std::path::PathBuf;

pub mod audio;
pub mod core_audio;
#[path = "../unix/files.rs"]
pub mod files;
pub mod hotkey;
mod keyboard;
pub mod keys;
pub mod matrix;
pub mod paste;
pub mod quiet;
pub mod run_loop;
pub mod target;
pub mod typing;

pub use self::core_audio as devices;
pub use self::core_audio::nanos;

pub fn data_dir() -> Option<PathBuf> {
    Some(std::env::home_dir()?.join("Library/Application Support/rym"))
}
