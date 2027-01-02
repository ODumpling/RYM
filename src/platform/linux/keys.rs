//! The keys that can be a shortcut, with their codes from `linux/input-event-codes.h`.

use crate::shortcut::{Key, function, modifier};

pub(crate) const KEYS: [Key; 16] = [
    modifier("Left Control", 29, 0x1),
    modifier("Left Shift", 42, 0x2),
    modifier("Right Shift", 54, 0x4),
    modifier("Left Super", 125, 0x8),
    modifier("Right Super", 126, 0x10),
    modifier("Left Alt", 56, 0x20),
    modifier("Right Alt", 100, 0x40),
    modifier("Right Control", 97, 0x80),
    function("F13", 183),
    function("F14", 184),
    function("F15", 185),
    function("F16", 186),
    function("F17", 187),
    function("F18", 188),
    function("F19", 189),
    function("F20", 190),
];

/// Not Right Alt: many apps open their menu when it is used alone, and it types on many layouts.
pub(crate) const HOLD: Key = KEYS[7];
