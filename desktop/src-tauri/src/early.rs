//! Answers the dictation keys while the app starts, when nothing can record yet.

use std::sync::{Arc, Mutex};

use rym::hotkey::Listener;
use rym::session::Input;
use rym::shortcut::{KeyEvent, Shortcuts, Taps};
use tauri::{AppHandle, Manager};

use crate::dictation::log;
use crate::overlay;
use crate::shortcuts::ShortcutSettings;

#[derive(Default)]
struct Presses {
    taps: Taps,
    /// The push-to-talk key is down and nothing else was used.
    held: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Show,
    Withdraw,
}

impl Presses {
    fn on(&mut self, shortcuts: Shortcuts, event: KeyEvent) -> Option<Answer> {
        let tapped = self.taps.on(event);
        match shortcuts.input(event, tapped)? {
            Input::Press => {
                self.held = true;
                Some(Answer::Show)
            }
            Input::Toggle => Some(Answer::Show),
            Input::Release => {
                self.held = false;
                None
            }
            Input::OtherKey | Input::Cancel => {
                std::mem::take(&mut self.held).then_some(Answer::Withdraw)
            }
            _ => None,
        }
    }
}

/// Says in the overlay that RYM is not ready, each time the user tries to dictate. Drop the listener
/// before the engine listens. Never drop it in `ShortcutSettings::with`, because that waits for a
/// key in progress, which waits for the shortcuts.
pub fn listen(app: &AppHandle) -> Option<Listener> {
    let app = app.clone();
    let presses = Arc::new(Mutex::new(Presses::default()));
    let listener = Listener::start(move |event, _| {
        let shortcuts = app.state::<ShortcutSettings>().with(|shortcuts| shortcuts);
        let answer = presses.lock().unwrap().on(shortcuts, event);
        match answer {
            Some(Answer::Show) => overlay::not_ready(&app),
            Some(Answer::Withdraw) => overlay::withdraw_not_ready(&app),
            None => {}
        }
    });
    listener
        .inspect_err(|error| log(format!("cannot listen during the start: {error:#}")))
        .ok()
}

#[cfg(test)]
mod tests {
    use rym::shortcut::Key;

    use super::Answer::{Show, Withdraw};
    use super::*;

    fn key(name: &str) -> Key {
        name.parse().unwrap()
    }

    fn down(name: &str) -> KeyEvent {
        KeyEvent::Down {
            key: key(name),
            alone: true,
            clicks: 0,
        }
    }

    fn up(name: &str) -> KeyEvent {
        KeyEvent::Up {
            key: key(name),
            clicks: 0,
        }
    }

    fn answers<const N: usize>(events: [KeyEvent; N]) -> [Option<Answer>; N] {
        let shortcuts = Shortcuts::new(key("Right Shift"), Some(key("Left Control"))).unwrap();
        let mut presses = Presses::default();
        events.map(|event| presses.on(shortcuts, event))
    }

    #[test]
    fn a_hold_is_answered_at_once_and_its_release_changes_nothing() {
        let hold = [down("Right Shift"), up("Right Shift")];
        assert_eq!(answers(hold), [Some(Show), None]);
    }

    #[test]
    fn each_use_of_the_hands_free_key_is_a_new_attempt() {
        let taps = [
            down("Left Control"),
            up("Left Control"),
            down("Left Control"),
            up("Left Control"),
        ];
        assert_eq!(answers(taps), [None, Some(Show), None, Some(Show)]);
    }

    #[test]
    fn a_combination_or_escape_withdraws_the_answer_once() {
        for other in [KeyEvent::Other, KeyEvent::Escape, down("Left Shift")] {
            let typed = [down("Right Shift"), other, other, up("Right Shift")];
            assert_eq!(
                answers(typed),
                [Some(Show), Some(Withdraw), None, None],
                "{other:?}"
            );
        }
    }

    #[test]
    fn typing_after_the_release_leaves_the_answer() {
        let typed = [
            down("Right Shift"),
            up("Right Shift"),
            KeyEvent::Other,
            KeyEvent::Escape,
        ];
        assert_eq!(answers(typed), [Some(Show), None, None, None]);
    }

    #[test]
    fn other_keys_get_no_answer() {
        let others = [
            down("F13"),
            up("F13"),
            KeyEvent::Other,
            KeyEvent::Escape,
            KeyEvent::Missed,
        ];
        assert_eq!(answers(others), [None; 5]);
    }
}
