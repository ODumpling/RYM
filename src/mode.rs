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
    /// Has S1-mini by Superwhisper tidy an English transcript.
    Clean(Clean),
    Custom(CustomMode),
}

/// The settings of [`Mode::Clean`]. They are all that S1-mini understands: it follows no instructions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clean {
    pub styling: Styling,
    pub structure: Structure,
    /// What the text is for.
    pub context: TextKind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Styling {
    Casual,
    SemiCasual,
    #[default]
    SemiFormal,
    Formal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Structure {
    #[default]
    Prose,
    Lists,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextKind {
    #[default]
    General,
    Email,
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
    /// A service on the internet, with the user's own key. This is the consent to send it the
    /// transcript, the instructions and the examples of this mode. [`Access::Remote`] is the one for
    /// each source, and also counts only for this service.
    #[serde(untagged)]
    Cloud(Service),
}

/// Who runs a language model on the internet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Service {
    /// It was `cloud` in the settings while it was the only one.
    #[serde(alias = "cloud")]
    Anthropic,
    OpenAi,
    Google,
}

impl Service {
    /// In the order in which the user sees them.
    pub const ALL: [Self; 3] = [Self::Anthropic, Self::OpenAi, Self::Google];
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
