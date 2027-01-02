//! What every system does in its own way, as in `src/platform.rs` of `rym`. Each has a folder with the
//! same modules.

#[cfg_attr(target_os = "linux", path = "platform/linux/mod.rs")]
#[cfg_attr(target_os = "macos", path = "platform/macos/mod.rs")]
mod system;

pub use self::system::*;

/// Where a [`panel::Panel`] is until the user moves it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// In the middle at the bottom, over everything. The page draws its own shapes and shadows, and
    /// leaves the space around them transparent.
    Bottom,
    /// At the bottom right, because systems show their notifications at the top. The
    /// page fills it.
    Corner,
}

/// The mouse, as far as a panel knows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mouse {
    /// `None` if the system tells only about a mouse that moves on the panel.
    pub at: Option<(f64, f64)>,
    pub is_on_panel: bool,
}
