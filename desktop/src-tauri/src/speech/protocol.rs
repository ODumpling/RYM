//! What RYM and its helper `rym-speech-model` say to each other: one JSON value per line, over the
//! helper's standard input and output. Both programs compile this file.
//!
//! The helper takes one [`Request::Load`], then any number of [`Request::Read`], one at a time. It answers
//! each with one [`Reply`]. It ends when its input ends.

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub enum Request {
    Load(PathBuf),
    /// After the line come this many mono samples at 16 kHz, each as an `f32` in little endian.
    Read {
        samples: usize,
        /// Whether the caller needs to know when each sentence was said, as far as the model knows.
        times: bool,
    },
    /// Ends the `Read` before it with [`Problem::Cancelled`], unless it is already done.
    Cancel,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    Loaded,
    /// In order. Empty if the model heard no words.
    Text(Vec<Segment>),
    Problem(Problem),
}

/// Its times are from the first sample on. They can be after the last one.
#[derive(Debug, Serialize, Deserialize)]
pub struct Segment {
    pub start: Duration,
    pub end: Duration,
    pub text: String,
}

/// Never holds any of the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Problem {
    /// The runtime cannot load the file.
    Unusable,
    OutOfMemory,
    /// The text was still not complete when the runtime gave up.
    Endless,
    Cancelled,
    /// The runtime failed for another reason.
    Failed,
}
