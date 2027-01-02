//! The keys that press the buttons of a notice, because the overlay never takes the keyboard.
//!
//! macOS gives them to RYM and not to the app in front. So RYM has them only while a notice shows.

use anyhow::Result;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use serde::Serialize;

use super::takes::View;

/// The page shows the same letters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Key {
    Copy,
    Dismiss,
}

pub struct Keys {
    manager: GlobalHotKeyManager,
    registered: Vec<Key>,
}

impl Key {
    /// Without Option: the right one is the push-to-talk key at first, and VoiceOver has
    /// Control-Option.
    fn hot_key(self) -> HotKey {
        let letter = match self {
            Self::Copy => Code::KeyC,
            Self::Dismiss => Code::KeyD,
        };
        let modifiers = Modifiers::CONTROL | Modifiers::SHIFT | Modifiers::META;
        HotKey::new(Some(modifiers), letter)
    }

    fn spoken(self) -> &'static str {
        match self {
            Self::Copy => "Control Shift Command C copies.",
            Self::Dismiss => "Control Shift Command D dismisses.",
        }
    }
}

impl Keys {
    /// Calls `pressed` on the main thread. Call this there too, and only once.
    pub fn new(pressed: impl Fn(Key) + Send + Sync + 'static) -> Result<Self> {
        let manager = GlobalHotKeyManager::new()?;
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            let mut keys = [Key::Copy, Key::Dismiss].into_iter();
            if event.state == HotKeyState::Pressed
                && let Some(key) = keys.find(|key| key.hot_key().id() == event.id)
            {
                pressed(key);
            }
        }));
        Ok(Self {
            manager,
            registered: Vec::new(),
        })
    }

    /// Takes the keys of `view` and gives back all others. Returns those that work: another app can
    /// have reserved one. Call it on the main thread.
    pub fn follow(&mut self, view: &View) -> Vec<Key> {
        let mut keys = keys_of(view);
        for key in &self.registered {
            if !keys.contains(key)
                && let Err(error) = self.manager.unregister(key.hot_key())
            {
                eprintln!("cannot give back a key: {error}");
            }
        }
        keys.retain(|key| {
            self.registered.contains(key)
                || match self.manager.register(key.hot_key()) {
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

fn keys_of(view: &View) -> Vec<Key> {
    match view {
        View::Notice { can_copy: true, .. } => vec![Key::Copy, Key::Dismiss],
        View::Notice { .. } => vec![Key::Dismiss],
        _ => Vec::new(),
    }
}

/// What VoiceOver says about a notice. An error in `detail` can lack its period.
pub fn announcement(title: &str, detail: &str, keys: &[Key]) -> String {
    let mut text = format!("{title}. {}.", detail.trim_end_matches('.'));
    for key in keys {
        text.push(' ');
        text.push_str(key.spoken());
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(can_copy: bool) -> View {
        View::Notice {
            title: "Not pasted",
            detail: "The focus moved.".into(),
            can_copy,
            brief: false,
        }
    }

    #[test]
    fn only_a_notice_has_keys() {
        assert_eq!(keys_of(&notice(true)), [Key::Copy, Key::Dismiss]);
        assert_eq!(keys_of(&notice(false)), [Key::Dismiss]);
        for view in [
            View::Hidden,
            View::Recording {
                context: vec![],
                preview: Default::default(),
            },
            View::Transcribing { context: vec![] },
            View::Formatting {
                service: None,
                context: vec![],
            },
            View::Pasting,
        ] {
            assert_eq!(keys_of(&view), [], "{view:?}");
        }
    }

    #[test]
    fn voiceover_hears_only_the_keys_that_work() {
        assert_eq!(
            announcement("Not pasted", "The focus moved.", &[Key::Copy, Key::Dismiss]),
            "Not pasted. The focus moved. Control Shift Command C copies. \
             Control Shift Command D dismisses."
        );
        assert_eq!(
            announcement("Could not record", "unplugged", &[Key::Dismiss]),
            "Could not record. unplugged. Control Shift Command D dismisses."
        );
        assert_eq!(
            announcement("Not pasted", "The focus moved.", &[]),
            "Not pasted. The focus moved."
        );
    }
}
