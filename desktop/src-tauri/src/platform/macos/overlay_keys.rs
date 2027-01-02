//! Keys that macOS gives to RYM and not to the app in front.

use anyhow::Result;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::overlay::keys::Key;

pub struct Keys {
    manager: GlobalHotKeyManager,
    registered: Vec<Key>,
}

/// Without Option: the right one is the push-to-talk key at first, and VoiceOver has Control-Option.
fn hot_key(key: Key) -> HotKey {
    let letter = match key {
        Key::Copy => Code::KeyC,
        Key::Dismiss => Code::KeyD,
    };
    let modifiers = Modifiers::CONTROL | Modifiers::SHIFT | Modifiers::META;
    HotKey::new(Some(modifiers), letter)
}

impl Keys {
    /// Calls `pressed` on the main thread. Call this there too, and only once.
    pub fn new(pressed: impl Fn(Key) + Send + Sync + 'static) -> Result<Self> {
        let manager = GlobalHotKeyManager::new()?;
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            let mut keys = [Key::Copy, Key::Dismiss].into_iter();
            if event.state == HotKeyState::Pressed
                && let Some(key) = keys.find(|key| hot_key(*key).id() == event.id)
            {
                pressed(key);
            }
        }));
        Ok(Self {
            manager,
            registered: Vec::new(),
        })
    }

    /// Takes these keys and gives back all others. Returns those that work: another app can have
    /// reserved one. Call it on the main thread.
    pub fn follow(&mut self, mut keys: Vec<Key>) -> Vec<Key> {
        for key in &self.registered {
            if !keys.contains(key)
                && let Err(error) = self.manager.unregister(hot_key(*key))
            {
                eprintln!("cannot give back a key: {error}");
            }
        }
        keys.retain(|key| {
            self.registered.contains(key)
                || match self.manager.register(hot_key(*key)) {
                    Ok(()) => true,
                    Err(error) => {
                        eprintln!("cannot use a key for the overlay: {error}");
                        false
                    }
                }
        });
        self.registered.clone_from(&keys);
        keys
    }
}
