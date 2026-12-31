//! The keys that dictate, and what the keyboard says to a session.

use std::fmt;

use anyhow::{Context, Error, Result, ensure};
use core_graphics::event::{CGKeyCode, KeyCode};

use crate::session::Input;

/// A key that can be a shortcut. RYM only listens, so the app in front gets the key too. That rules
/// out every key that types or runs a command. A modifier key does nothing on its own, and apps
/// rarely use F13 to F20.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    name: &'static str,
    pub(crate) code: CGKeyCode,
    /// The event flag that is set while a modifier key is down. `None` for a function key.
    pub(crate) flag: Option<u64>,
}

const fn modifier(name: &'static str, code: CGKeyCode, flag: u64) -> Key {
    let flag = Some(flag);
    Key { name, code, flag }
}

const fn function(name: &'static str, code: CGKeyCode) -> Key {
    let flag = None;
    Key { name, code, flag }
}

pub(crate) const FN_DOWN: u64 = 0x80_0000;

/// The flags are `NX_DEVICE…KEYMASK`, because the general ones do not tell left from right.
pub(crate) const KEYS: [Key; 17] = [
    modifier("Left Control", KeyCode::CONTROL, 0x1),
    modifier("Left Shift", KeyCode::SHIFT, 0x2),
    modifier("Right Shift", KeyCode::RIGHT_SHIFT, 0x4),
    modifier("Left Command", KeyCode::COMMAND, 0x8),
    modifier("Right Command", KeyCode::RIGHT_COMMAND, 0x10),
    modifier("Left Option", KeyCode::OPTION, 0x20),
    modifier("Right Option", KeyCode::RIGHT_OPTION, 0x40),
    modifier("Right Control", KeyCode::RIGHT_CONTROL, 0x2000),
    modifier("Fn", KeyCode::FUNCTION, FN_DOWN),
    function("F13", KeyCode::F13),
    function("F14", KeyCode::F14),
    function("F15", KeyCode::F15),
    function("F16", KeyCode::F16),
    function("F17", KeyCode::F17),
    function("F18", KeyCode::F18),
    function("F19", KeyCode::F19),
    function("F20", KeyCode::F20),
];

const RIGHT_OPTION: Key = KEYS[6];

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
            hold: RIGHT_OPTION,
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
    /// macOS paused the listener, so it may have missed any of the above.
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
