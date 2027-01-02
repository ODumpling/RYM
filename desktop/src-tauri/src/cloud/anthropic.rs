//! Claude, through the Messages API of Anthropic.

use serde_json::{Value, json};

use super::{Api, MAX_TOKENS, Problem, parts, turn, turns};
use crate::formatting::Prompt;

const VERSION: &str = "2026-10-21";
const MODEL: &str = "claude-haiku-5-5";

pub const API: Api = Api {
    name: "Anthropic",
    model: "Claude Haiku 5.5",
    url: "https://api.anthropic.com",
    write: "/v1/messages",
    check: "/v1/models/claude-haiku-5-5",
    item: "io.github.odumpling.rym.anthropic",
    console: "the Claude Console",
    keys: "platform.claude.com",
    placeholder: "sk-ant-…",
    advice: " In the Claude Console, check that your API key is for one workspace, and check your \
             spend limit.",
    key_advice: "",
    headers: |key| {
        vec![
            ("Authorization", format!("Bearer {key}")),
            ("anthropic-version", VERSION.into()),
        ]
    },
    message,
    written,
    problem: |error| {
        // Too many requests at once have the same status.
        let limit = error["details"]["error_code"] == "enforced_spend_limit_reached";
        limit.then_some(Problem::NoCredit)
    },
};

fn message(prompt: &Prompt) -> Value {
    json!({
        "model": MODEL,
        "max_tokens": MAX_TOKENS,
        // A person waits, and an edit needs little thought.
        "output_config": {"effort": "low"},
        "system": prompt.task,
        "messages": turns(prompt, "assistant", turn),
    })
}

fn written(reply: &Value) -> Result<String, Problem> {
    match reply["stop_reason"].as_str() {
        Some("end_turn") => {}
        Some("refusal") => return Err(Problem::Declined),
        Some("max_tokens" | "model_context_window_exceeded") => return Err(Problem::TooLong),
        _ => return Err(Problem::Unexpected),
    }
    let content = parts(&reply["content"])?.iter();
    let text = content.filter(|block| block["type"] == "text");
    Ok(text.filter_map(|block| block["text"].as_str()).collect())
}
