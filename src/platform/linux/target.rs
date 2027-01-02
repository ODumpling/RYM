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

/// The app that has the focus, by the ID that its windows give to the desktop.
pub fn app() -> Option<String> {
    Desktop::connect().ok()?.app().ok()?
}

/// Calls back each time that another app has the focus. Returns when the desktop is gone, or at once if
/// it does not tell.
pub fn watch_app(mut changed: impl FnMut()) {
    let Ok(desktop) = Desktop::connect() else {
        return;
    };
    let mut known = None;
    while let Ok(next) = desktop.next_app(known.as_deref()) {
        known = next;
        changed();
    }
}

/// Wayland keeps what was selected last in any window, which need not be the focused one. So RYM does
/// not take that for the selection.
pub fn selected_text(_limit: usize) -> Result<String, Unavailable> {
    Err(Unavailable::NoAnswer)
}
