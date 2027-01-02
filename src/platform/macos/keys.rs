//! The keys that can be a shortcut.

use core_graphics::event::KeyCode;

use crate::shortcut::{Key, function, modifier};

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

pub(crate) const HOLD: Key = KEYS[6];
