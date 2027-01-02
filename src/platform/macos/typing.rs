//! Types a text key by key, for apps that take no paste, such as a remote desktop.

use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail, ensure};
use clap::ValueEnum;
use core_graphics::event::{CGEvent, CGEventFlags, CGEventTapLocation, CGEventType, CGKeyCode};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use unicode_normalization::UnicodeNormalization;

use super::{keyboard, paste, run_loop};
use crate::platform::target::{self, Target};

/// Only what the user does. Events that an app posts do not count.
const HARDWARE: CGEventSourceStateID = CGEventSourceStateID::HIDSystemState;
const SHIFT: CGKeyCode = 56;
/// Shift, and that it is the left one.
const SHIFT_DOWN: u64 = 0x2_0002;
/// Shift, Control, Option and Command.
const MODIFIERS: u64 = 0x1e_0000;
const RELEASE: Duration = Duration::from_secs(5);

unsafe extern "C" {
    fn CGEventSourceFlagsState(state: CGEventSourceStateID) -> u64;
    fn CGEventSourceCounterForEventType(state: CGEventSourceStateID, kind: CGEventType) -> u32;
}

/// The Windows keyboard layout of the computer that gets the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Layout {
    Us,
    Gb,
}

/// How the keys reach the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Route {
    /// Straight to the app, so that no other app can get one.
    App,
    /// Like those of a real keyboard, to the app that has the focus.
    Session,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Press {
    character: char,
    key: CGKeyCode,
    shift: bool,
}

/// The key, and what it types without and with Shift. A layout can have its own entry for a key instead.
const KEYS: [(CGKeyCode, char, char); 44] = [
    (18, '1', '!'),
    (19, '2', '@'),
    (20, '3', '#'),
    (21, '4', '$'),
    (23, '5', '%'),
    (22, '6', '^'),
    (26, '7', '&'),
    (28, '8', '*'),
    (25, '9', '('),
    (29, '0', ')'),
    (27, '-', '_'),
    (24, '=', '+'),
    (12, 'q', 'Q'),
    (13, 'w', 'W'),
    (14, 'e', 'E'),
    (15, 'r', 'R'),
    (17, 't', 'T'),
    (16, 'y', 'Y'),
    (32, 'u', 'U'),
    (34, 'i', 'I'),
    (31, 'o', 'O'),
    (35, 'p', 'P'),
    (33, '[', '{'),
    (30, ']', '}'),
    (0, 'a', 'A'),
    (1, 's', 'S'),
    (2, 'd', 'D'),
    (3, 'f', 'F'),
    (5, 'g', 'G'),
    (4, 'h', 'H'),
    (38, 'j', 'J'),
    (40, 'k', 'K'),
    (37, 'l', 'L'),
    (41, ';', ':'),
    (6, 'z', 'Z'),
    (7, 'x', 'X'),
    (8, 'c', 'C'),
    (9, 'v', 'V'),
    (11, 'b', 'B'),
    (45, 'n', 'N'),
    (46, 'm', 'M'),
    (43, ',', '<'),
    (47, '.', '>'),
    (44, '/', '?'),
];

impl Layout {
    /// `iso` tells whether this Mac has the extra key beside the left Shift. macOS then swaps the
    /// codes of that key and the one left of 1.
    fn press(self, character: char, iso: bool) -> Option<Press> {
        let (left_of_1, beside_shift) = if iso { (10, 50) } else { (50, 10) };
        let own = match self {
            Self::Us => vec![
                (left_of_1, '`', '~'),
                (42, '\\', '|'),
                (39, '\'', '"'),
                (49, ' ', ' '),
            ],
            Self::Gb => vec![
                (left_of_1, '`', '¬'),
                (beside_shift, '\\', '|'),
                (42, '#', '~'),
                (39, '\'', '@'),
                (19, '2', '"'),
                (20, '3', '£'),
                (49, ' ', ' '),
            ],
        };
        let shared = KEYS
            .iter()
            .filter(|(key, ..)| own.iter().all(|(other, ..)| other != key));
        own.iter().chain(shared).find_map(|&(key, plain, shifted)| {
            let shift = character != plain;
            (!shift || character == shifted).then_some(Press {
                character,
                key,
                shift,
            })
        })
    }

    /// The keys for all of `text`, or an error that names what has none.
    fn presses(self, text: &str, iso: bool) -> Result<Vec<Press>> {
        let (mut presses, mut missing) = (Vec::new(), Vec::new());
        for character in plain(text).chars() {
            match self.press(character, iso) {
                Some(press) => presses.push(press),
                None if missing.contains(&character) => {}
                None => missing.push(character),
            }
        }
        ensure!(
            missing.is_empty(),
            "nothing typed: this keyboard layout has no key for {}",
            missing.iter().collect::<String>().escape_debug()
        );
        Ok(presses)
    }
}

/// The text in one line, with the quotes and dashes that are on a keyboard. Enter could send a
/// message or run a command.
fn plain(text: &str) -> String {
    let mut plain = String::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if !plain.is_empty() {
            plain.push(' ');
        }
        for character in line.nfc() {
            match character {
                '‘' | '’' => plain.push('\''),
                '“' | '”' => plain.push('"'),
                '‐'..='―' | '−' => plain.push('-'),
                '…' => plain.push_str("..."),
                '\t' | '\u{a0}' | '\u{202f}' => plain.push(' '),
                other => plain.push(other),
            }
        }
    }
    plain
}

/// Types `text` into the focused field, with `pause` after each key. Stops when the user presses a
/// key, clicks or goes to another app. Nothing can tell whether the text arrived.
pub fn type_text(text: &str, layout: Layout, route: Route, pause: Duration) -> Result<()> {
    paste::ensure_access()?;
    let presses = layout.presses(text, run_loop::on_main_thread(|| Ok(keyboard::is_iso()))?)?;
    ensure!(!presses.is_empty(), "no text to type");
    let target = Target::current().ok_or_else(|| anyhow!("no app has the focus"))?;
    // A held key would turn the text into shortcuts.
    let deadline = Instant::now() + RELEASE;
    while unsafe { CGEventSourceFlagsState(HARDWARE) } & MODIFIERS != 0 {
        ensure!(
            Instant::now() < deadline,
            "nothing typed: a modifier key is down"
        );
        thread::sleep(Duration::from_millis(10));
    }
    if let Err(reason) = target.check(Target::current) {
        bail!("nothing typed: {reason:?}");
    }
    let source = CGEventSource::new(CGEventSourceStateID::Private)
        .map_err(|()| anyhow!("cannot create a keyboard event source"))?;
    let send = |event: &CGEvent| match route {
        Route::App => event.post_to_pid(target.app),
        Route::Session => event.post(CGEventTapLocation::Session),
    };
    let touched = input();
    for (typed, press) in presses.iter().enumerate() {
        ensure!(
            input() == touched && target::app() == Some(target.app),
            "stopped after {typed} of {} characters",
            presses.len()
        );
        // All of them exist before the first is sent, so that no key stays down.
        for event in press.events(&source)? {
            send(&event);
            thread::sleep(pause / 4);
        }
        if !press.shift {
            thread::sleep(pause / 2);
        }
    }
    Ok(())
}

impl Press {
    fn events(self, source: &CGEventSource) -> Result<Vec<CGEvent>> {
        let event = |key, down, flags| {
            let event = CGEvent::new_keyboard_event(source.clone(), key, down)
                .map_err(|()| anyhow!("cannot create a key press"))?;
            event.set_flags(CGEventFlags::from_bits_retain(flags));
            Ok(event)
        };
        let held = if self.shift { SHIFT_DOWN } else { 0 };
        // A remote desktop sends on either the key or the character, so each event has both.
        let key = |down| {
            let event = event(self.key, down, held)?;
            event.set_string(self.character.encode_utf8(&mut [0; 4]));
            Ok(event)
        };
        if self.shift {
            [
                event(SHIFT, true, SHIFT_DOWN),
                key(true),
                key(false),
                event(SHIFT, false, 0),
            ]
            .into_iter()
            .collect()
        } else {
            [key(true), key(false)].into_iter().collect()
        }
    }
}

/// Changes when the user presses a key or clicks.
fn input() -> [u32; 4] {
    [
        CGEventType::KeyDown,
        CGEventType::LeftMouseDown,
        CGEventType::RightMouseDown,
        CGEventType::OtherMouseDown,
    ]
    .map(|kind| unsafe { CGEventSourceCounterForEventType(HARDWARE, kind) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(layout: Layout, text: &str) -> Vec<(CGKeyCode, bool)> {
        let presses = layout.presses(text, true).unwrap();
        presses.iter().map(|it| (it.key, it.shift)).collect()
    }

    #[test]
    fn symbols_follow_the_layout() {
        assert_eq!(
            typed(Layout::Us, "@\"#"),
            [(19, true), (39, true), (20, true)]
        );
        assert_eq!(
            typed(Layout::Gb, "@\"#"),
            [(39, true), (19, true), (42, false)]
        );
        assert_eq!(
            typed(Layout::Gb, "£~|\\"),
            [(20, true), (42, true), (50, true), (50, false)]
        );
        assert_eq!(typed(Layout::Gb, "aA 23"), typed(Layout::Us, "aA 23"));
    }

    #[test]
    fn each_printable_character_has_a_key_that_types_it() {
        for (layout, name, more) in [(Layout::Us, "US", ""), (Layout::Gb, "British-PC", "£¬")] {
            for character in (' '..='~').chain(more.chars()) {
                let press = layout.press(character, true).expect("a key");
                // The US layout of macOS names these by the position on an ANSI keyboard.
                let key = match (layout, press.key) {
                    (Layout::Us, 10) => 50,
                    (_, key) => key,
                };
                let found = keyboard::tests::character(name, key, press.shift);
                assert_eq!(found, character.to_string(), "{layout:?}");
            }
        }
    }

    #[test]
    fn the_text_becomes_one_line_of_plain_characters() {
        assert_eq!(
            plain("“Hi” – it’s me…\r\n\n  1.\tcafe\u{301}\n"),
            "\"Hi\" - it's me... 1. café"
        );
    }

    #[test]
    fn a_text_with_a_character_without_a_key_is_refused_as_a_whole() {
        let refused = Layout::Us.presses("£5 é £6", true).unwrap_err();
        assert!(refused.to_string().ends_with("no key for £é"), "{refused}");
    }
}
