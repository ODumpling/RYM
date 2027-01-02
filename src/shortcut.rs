//! The keys that dictate, and what the keyboard says to a session.

use std::fmt;

use anyhow::{Context, Error, Result, ensure};

use crate::platform::keys::{HOLD, KEYS};
use crate::session::Input;

/// A key that can be a shortcut. RYM only listens, so the app in front gets the key too. That rules
/// out every key that types or runs a command. A modifier key does nothing on its own, and apps
/// rarely use F13 to F20.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    name: &'static str,
    /// What the system calls it.
    pub(crate) code: u16,
    /// A bit of its own for a modifier key. On a Mac, it is the event flag that is set while the key is
    /// down. `None` for a function key.
    pub(crate) flag: Option<u64>,
}

pub(crate) const fn modifier(name: &'static str, code: u16, flag: u64) -> Key {
    let flag = Some(flag);
    Key { name, code, flag }
}

pub(crate) const fn function(name: &'static str, code: u16) -> Key {
    let flag = None;
    Key { name, code, flag }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.name)
    }
}

impl std::str::FromStr for Key {
    type Err = Error;

    fn from_str(name: &str) -> Result<Self> {
        let key = KEYS.iter().find(|key| key.name == name);
        key.copied()
            .with_context(|| format!("no shortcut key is called {name:?}"))
    }
}

/// Two different keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcuts {
    hold: Key,
    toggle: Option<Key>,
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self {
            hold: HOLD,
            toggle: None,
        }
    }
}

impl Shortcuts {
    pub fn new(hold: Key, toggle: Option<Key>) -> Result<Self> {
        ensure!(toggle != Some(hold), "{hold} cannot do both");
        Ok(Self { hold, toggle })
    }

    /// Push-to-talk: records while it is down.
    pub fn hold(&self) -> Key {
        self.hold
    }

    /// Hands-free: starts a recording, and finishes it the next time.
    pub fn toggle(&self) -> Option<Key> {
        self.toggle
    }

    /// What `event` means to a session. `tapped` is the answer of [`Taps::on`] to the same event.
    pub fn input(&self, event: KeyEvent, tapped: Option<Key>) -> Option<Input> {
        match event {
            _ if tapped.is_some() && tapped == self.toggle => Some(Input::Toggle),
            KeyEvent::Down { key, .. } if key == self.hold => Some(Input::Press),
            KeyEvent::Up { key, .. } if key == self.hold => Some(Input::Release),
            KeyEvent::Up { .. } | KeyEvent::Missed => None,
            KeyEvent::Escape => Some(Input::Cancel),
            KeyEvent::Down { .. } | KeyEvent::Other => Some(Input::OtherKey),
        }
    }
}

/// A change of the keyboard. Repeats of a key that stays down are not changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyEvent {
    Down {
        key: Key,
        /// No other modifier key is down.
        alone: bool,
        /// How often the mouse was clicked or scrolled so far.
        clicks: u32,
    },
    Up {
        key: Key,
        clicks: u32,
    },
    Escape,
    /// Any other key that cannot be a shortcut went down.
    Other,
    /// The listener was interrupted, so it may have missed any of the above.
    Missed,
}

/// Recognizes a key that is used alone. A function key counts at once. A modifier key counts when it
/// comes up and nothing else was used, so Command-C and an Option-click are not taps.
#[derive(Default)]
pub struct Taps {
    /// A modifier key that is down, and the clicks before it.
    down: Option<(Key, u32)>,
}

impl Taps {
    /// Returns the key whose tap this event completes.
    pub fn on(&mut self, event: KeyEvent) -> Option<Key> {
        let down = self.down.take();
        match event {
            KeyEvent::Down {
                key,
                alone: true,
                clicks,
            } => {
                if key.flag.is_none() {
                    return Some(key);
                }
                self.down = Some((key, clicks));
                None
            }
            KeyEvent::Up { key, clicks } => (down == Some((key, clicks))).then_some(key),
            _ => None,
        }
    }
}
