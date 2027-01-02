//! Puts a text into the focused field. How is up to the platform.

use std::fmt;

pub use crate::platform::paste::*;

/// What happened to a text. Unless it is `Confirmed`, offer the text to the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// The text is in the intended field.
    Confirmed,
    /// The paste shortcut was sent, but the field does not show the text. It may still have
    /// arrived, so pasting again could duplicate it.
    Unconfirmed,
    /// Nothing was sent.
    Skipped(Skipped),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skipped {
    FocusChanged,
    SecureField,
    /// The formatted text comes from only the start of the selection, and would replace all of it.
    SelectionTruncated,
}

impl fmt::Display for Delivery {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::Confirmed => "pasted",
            Self::Unconfirmed => "sent the paste, but cannot confirm that it arrived",
            Self::Skipped(Skipped::FocusChanged) => "not pasted: the focus changed",
            Self::Skipped(Skipped::SecureField) => "not pasted: this is a password field",
            Self::Skipped(Skipped::SelectionTruncated) => {
                "not pasted: the selected text is too long"
            }
        })
    }
}
