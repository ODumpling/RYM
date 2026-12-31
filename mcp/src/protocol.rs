//! What `rym-mcp` and the app say to each other: one request and one answer for each connection,
//! each a line of JSON. The program closes the connection once it has passed the answer on.

use std::time::Duration;

use serde::{Deserialize, Serialize};

/// A longer request is not from `rym-mcp`.
pub const MAX_REQUEST: usize = 1024;
/// About four hours of speech.
pub const MAX_ANSWER: usize = 256 * 1024;

/// For a client to take the answer and pass it on. After that, RYM no longer waits for it.
pub const ANSWER_LIMIT: Duration = Duration::from_secs(5);
/// For `rym-mcp` to ask, get the answer and start to pass it on. Its time begins before that of
/// RYM and ends well before it, so RYM still waits for each answer that starts.
pub const PROGRAM_LIMIT: Duration = Duration::from_secs(3);

/// There is no way to ask for a meeting or a file.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    List,
    /// The id of a share.
    Read(String),
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Shares(Vec<Listed>),
    Share(Shared),
    /// The same for a share that ended and for one that never was.
    NotShared,
    TooManyRequests,
}

#[derive(Serialize, Deserialize)]
pub struct Listed {
    pub share_id: String,
    pub title: String,
    pub kind: Kind,
    pub start: String,
    pub end: String,
}

#[derive(Serialize, Deserialize)]
pub struct Shared {
    pub title: String,
    pub kind: Kind,
    pub passages: Vec<Quote>,
}

#[derive(Serialize, Deserialize)]
pub struct Quote {
    pub start: String,
    pub end: String,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Summary,
    Transcript,
}

pub fn line(value: &impl Serialize) -> Vec<u8> {
    let mut line = serde_json::to_vec(value).expect("plain data");
    line.push(b'\n');
    line
}
