use rym::session::Input::{self, Cancel, OtherKey, Press, Release, Toggle};
use rym::shortcut::KeyEvent::{self, Escape, Other};
use rym::shortcut::{Key, Shortcuts, Taps};

/// By its name on a Mac.
fn key(name: &str) -> Key {
    let other = name.replace("Option", "Alt").replace("Command", "Super");
    name.parse().or_else(|_| other.parse()).unwrap()
}

fn down(name: &str) -> KeyEvent {
    KeyEvent::Down {
        key: key(name),
        alone: true,
        clicks: 0,
    }
}

/// With another modifier key already down.
fn down_too(name: &str) -> KeyEvent {
    KeyEvent::Down {
        key: key(name),
        alone: false,
        clicks: 0,
    }
}

fn up(name: &str) -> KeyEvent {
    up_after(name, 0)
}

fn up_after(name: &str, clicks: u32) -> KeyEvent {
    KeyEvent::Up {
        key: key(name),
        clicks,
    }
}

fn inputs(hold: &str, toggle: Option<&str>, events: &[KeyEvent]) -> Vec<Option<Input>> {
    let shortcuts = Shortcuts::new(key(hold), toggle.map(key)).unwrap();
    let mut taps = Taps::default();
    let input = |event: &KeyEvent| shortcuts.input(*event, taps.on(*event));
    events.iter().map(input).collect()
}

#[test]
fn keys_become_inputs() {
    let command = Some("Right Command");
    for (name, hold, toggle, events, expected) in [
        (
            "a hold",
            "Right Option",
            command,
            vec![down("Right Option"), up("Right Option")],
            vec![Some(Press), Some(Release)],
        ),
        (
            "a hold that starts while Shift is still coming up",
            "Right Option",
            None,
            vec![
                down("Left Shift"),
                down_too("Right Option"),
                up("Left Shift"),
                up("Right Option"),
            ],
            vec![Some(OtherKey), Some(Press), None, Some(Release)],
        ),
        (
            "other keys and Escape",
            "F13",
            None,
            vec![down("F13"), Other, down("Right Option"), Escape, up("F13")],
            vec![
                Some(Press),
                Some(OtherKey),
                Some(OtherKey),
                Some(Cancel),
                Some(Release),
            ],
        ),
        (
            "a modifier key toggles when it comes up",
            "Right Option",
            command,
            vec![down("Right Command"), up("Right Command")],
            vec![Some(OtherKey), Some(Toggle)],
        ),
        (
            "a function key toggles when it goes down",
            "Right Option",
            Some("F13"),
            vec![down("F13"), up("F13"), down_too("F13")],
            vec![Some(Toggle), None, Some(OtherKey)],
        ),
        (
            "Command-C is not a tap",
            "Right Option",
            command,
            vec![down("Right Command"), Other, up("Right Command")],
            vec![Some(OtherKey), Some(OtherKey), None],
        ),
        (
            "a Command-click is not a tap",
            "Right Option",
            command,
            vec![down("Right Command"), up_after("Right Command", 1)],
            vec![Some(OtherKey), None],
        ),
        (
            "two modifier keys together are not a tap",
            "Right Option",
            command,
            vec![
                down("Right Command"),
                down_too("Left Shift"),
                up("Left Shift"),
                up("Right Command"),
            ],
            vec![Some(OtherKey), Some(OtherKey), None, None],
        ),
        (
            "without a hands-free key, a tap is any other key",
            "Right Option",
            None,
            vec![down("Right Command"), up("Right Command")],
            vec![Some(OtherKey), None],
        ),
    ] {
        assert_eq!(inputs(hold, toggle, &events), expected, "{name}");
    }
}

#[test]
fn one_key_cannot_have_both_shortcuts() {
    let defaults = Shortcuts::default();
    let hold = if cfg!(target_os = "macos") {
        "Right Option"
    } else {
        "Right Control"
    };
    assert_eq!(defaults.hold(), key(hold));
    assert_eq!(defaults.toggle(), None);
    assert!(Shortcuts::new(key("F13"), Some(key("F13"))).is_err());
    assert!(Shortcuts::new(key("Left Option"), Some(key("Right Option"))).is_ok());
}

#[test]
fn a_saved_key_is_read_by_its_name() {
    for name in ["Right Shift", "Left Control", "F20"] {
        assert_eq!(key(name).to_string(), name);
    }
    for name in ["", "A", "Caps Lock", "right option", "F12"] {
        assert!(name.parse::<Key>().is_err(), "{name}");
    }
}
