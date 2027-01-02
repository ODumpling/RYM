pub mod archive;
pub mod audio;
pub mod claim;
pub mod context;
pub mod engine;
pub mod format;
pub mod gguf;
pub mod hotkey;
mod keyboard;
pub mod live;
pub mod meeting;
pub mod mode;
mod model_file;
pub mod paste;
pub mod quiet;
pub mod review;
pub mod run_loop;
pub mod session;
pub mod shortcut;
pub mod speakers;
pub mod speech;
pub mod summary;
pub mod target;
pub mod transcribe;
pub mod typing;

/// Where rym keeps its models and settings. Tests point `RYM_DATA_DIR` somewhere else.
pub fn data_dir() -> anyhow::Result<std::path::PathBuf> {
    use anyhow::Context;
    if let Some(dir) = std::env::var_os("RYM_DATA_DIR") {
        return Ok(dir.into());
    }
    Ok(std::env::home_dir()
        .context("cannot find the home directory")?
        .join("Library/Application Support/rym"))
}
