//! The keys that can be a shortcut, with their virtual key codes.

use crate::shortcut::{Key, function, modifier};

pub(crate) const KEYS: [Key; 16] = [
    modifier("Left Control", 0xa2, 0x1),
    modifier("Left Shift", 0xa0, 0x2),
    modifier("Right Shift", 0xa1, 0x4),
    modifier("Left Windows", 0x5b, 0x8),
    modifier("Right Windows", 0x5c, 0x10),
    modifier("Left Alt", 0xa4, 0x20),
    modifier("Right Alt", 0xa5, 0x40),
    modifier("Right Control", 0xa3, 0x80),
    function("F13", 0x7c),
    function("F14", 0x7d),
    function("F15", 0x7e),
    function("F16", 0x7f),
    function("F17", 0x80),
    function("F18", 0x81),
    function("F19", 0x82),
    function("F20", 0x83),
];

/// Not Right Alt: many apps open their menu when it is used alone, and it types on many layouts.
pub(crate) const HOLD: Key = KEYS[7];
