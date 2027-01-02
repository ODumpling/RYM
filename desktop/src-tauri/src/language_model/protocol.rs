//! What RYM and its helper `rym-language-model` say to each other: one JSON value per line, over
//! the helper's standard input and output. Both programs compile this file.
//!
//! The helper takes one [`Request::Load`], then any number of [`Request::Generate`]
//! and [`Request::Measure`], one at a time. Or
//! it only takes a [`Request::Check`]. It answers each with one [`Reply`]. It ends when its input ends.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub enum Request {
    /// Finds out whether a file can be loaded, without its weights.
    Check(PathBuf),
    Load(PathBuf),
    Generate {
        messages: Vec<Message>,
        /// An answer that needs more ends with [`Problem::Endless`].
        max_tokens: u32,
    },
    /// Asks how much of the context these messages leave.
    Measure(Vec<Message>),
    /// Ends the `Generate` before it with [`Problem::Cancelled`], unless it is already done.
    Cancel,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    System,
    User,
    Assistant,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    /// Nothing says that the file does not work.
    Checked,
    Loaded,
    Text(String),
    /// The most tokens that an answer to the messages can have, 0 if they do not fit.
    Room(u32),
    Problem(Problem),
}

/// Never holds any of the text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Problem {
    /// macOS did not let the helper read the file.
    Unreadable,
    NotGguf,
    /// The file is cut off or damaged.
    Damaged,
    /// The runtime does not know this kind of model.
    Unsupported(String),
    /// It has no chat template, or one that does not work.
    NotChat,
    /// In bytes.
    TooLarge {
        needed: u64,
        limit: u64,
    },
    OutOfMemory,
    /// The messages do not fit into the context.
    TooLong,
    Endless,
    Cancelled,
    /// The runtime failed for another reason.
    Failed,
}
