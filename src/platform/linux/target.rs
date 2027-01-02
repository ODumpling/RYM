//! Where a dictation should land, as far as a Wayland desktop tells: the window that has the focus.
//! It names no field.

use crate::context::Unavailable;
use crate::paste::Skipped;
use crate::platform::wayland::{Desktop, Window};

/// What receives keystrokes.
#[derive(Clone, PartialEq)]
pub struct Target(Window);

impl Target {
    pub fn current() -> Option<Self> {
        Self::on(&*Desktop::connect().ok()?)
    }

    pub(super) fn on(desktop: &Desktop) -> Option<Self> {
        desktop.focused().ok()?.map(Self)
    }

    /// Whether a paste would still go here.
    pub(super) fn check(&self, desktop: &Desktop) -> Result<(), Skipped> {
        match Self::on(desktop) {
            Some(now) if now == *self => Ok(()),
            _ => Err(Skipped::FocusChanged),
        }
    }
}

/// Wayland keeps what was selected last in any window, which need not be the focused one. So RYM does
/// not take that for the selection.
pub fn selected_text(_limit: usize) -> Result<String, Unavailable> {
    Err(Unavailable::NoAnswer)
}
