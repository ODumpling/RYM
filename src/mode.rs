//! What becomes of a transcript before it is delivered.

use serde::{Deserialize, Serialize};

use crate::context::{Access, Sources};

/// The mode of one take. The engine asks for it when the take starts, so a later change of the
/// settings does not affect the take.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Delivers the transcript as it is, without a language model.
    #[default]
    Plain,
    Custom(CustomMode),
}

/// A writing style of the user. Never log what is in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomMode {
    /// Stays the same when the user renames the mode, and is never used again.
    pub id: String,
    pub name: String,
    // A new field needs a default too, or RYM cannot read the modes that were saved without it.
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub examples: Vec<Example>,
    /// The extra text that the mode may read. Everything is off until the user turns it on.
    #[serde(default)]
    pub context: Sources<Access>,
    #[serde(default)]
    pub model: ModelChoice,
}

/// The language model that applies a mode. Only the user changes it. If the chosen one fails, no other
/// takes its place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelChoice {
    /// None, so the transcript stays as it is.
    #[default]
    Off,
    /// On this Mac, without a network.
    Local,
    /// The service of Anthropic, with the user's own key. This is the consent to send it the transcript,
    /// the instructions and the examples of this mode. [`Access::Remote`] is the one for each source.
    Cloud,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Example {
    /// What the user says.
    pub spoken: String,
    /// What RYM should write for it.
    pub written: String,
}

/// Picks the mode of each take. The engine calls these one after the other.
pub trait PickMode: Send + Sync + 'static {
    /// The mode for the take that starts now. It runs while the input opens, and the take is not
    /// announced before it returns.
    fn pick(&self) -> Mode;

    /// The take with the last picked mode has recorded to its end. A take that is cancelled before,
    /// or whose input fails, never gets here.
    fn recorded(&self) {}
}

impl<F: Fn() -> Mode + Send + Sync + 'static> PickMode for F {
    fn pick(&self) -> Mode {
        self()
    }
}
