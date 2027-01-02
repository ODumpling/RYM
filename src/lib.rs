/// What texts call the computer that RYM runs on. A macro, so that `concat!` takes it.
#[cfg(target_os = "macos")]
#[macro_export]
macro_rules! computer {
    () => {
        "this Mac"
    };
}
#[cfg(not(target_os = "macos"))]
#[macro_export]
macro_rules! computer {
    () => {
        "this computer"
    };
}

pub mod archive;
pub mod audio;
pub mod claim;
pub mod context;
pub mod engine;
pub mod format;
pub mod gguf;
pub mod live;
pub mod meeting;
pub mod mode;
mod model_file;
pub mod paste;
mod platform;
pub mod quiet;
pub mod review;
pub mod session;
pub mod shortcut;
pub mod speakers;
pub mod speech;
pub mod summary;
pub mod transcribe;

#[cfg(target_os = "macos")]
pub use platform::typing;
pub use platform::{hotkey, run_loop, target};

/// Where rym keeps its models and settings. Tests point `RYM_DATA_DIR` somewhere else.
pub fn data_dir() -> anyhow::Result<std::path::PathBuf> {
    use anyhow::Context;
    if let Some(dir) = std::env::var_os("RYM_DATA_DIR") {
        return Ok(dir.into());
    }
    platform::data_dir().context("cannot find the home directory")
}
