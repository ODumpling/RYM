//! Gemini, through the Gemini API of Google.

use serde_json::{Value, json};

use super::{Api, MAX_TOKENS, Problem, parts, turns};
use crate::formatting::Prompt;

pub const API: Api = Api {
    name: "Google",
    model: "Gemini 3.5 Flash-Lite",
    url: "https://generativelanguage.googleapis.com",
    write: "/v1beta/models/gemini-3.5-flash-lite:generateContent",
    check: "/v1beta/models/gemini-3.5-flash-lite",
    item: "io.github.odumpling.rym.google",
    console: "Google AI Studio",
    keys: "aistudio.google.com/apikey",
    placeholder: "AQ.… or AIza…",
    advice: "",
    key_advice: " A new key can take a minute to work.",
    headers: |key| vec![("x-goog-api-key", key.into())],
    message,
    written,
    problem,
};

fn message(prompt: &Prompt) -> Value {
    let turn = |role: &str, text: &str| json!({"role": role, "parts": [{"text": text}]});
    json!({
        "systemInstruction": {"parts": [{"text": prompt.task}]},
        "contents": turns(prompt, "model", turn),
        "generationConfig": {
            "maxOutputTokens": MAX_TOKENS,
        },
    })
}

fn written(reply: &Value) -> Result<String, Problem> {
    if reply["promptFeedback"]["blockReason"].is_string() {
        return Err(Problem::Declined);
    }
    let candidate = &reply["candidates"][0];
    match candidate["finishReason"].as_str() {
        Some("STOP") => {}
        Some("MAX_TOKENS") => return Err(Problem::TooLong),
        Some("SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII") => {
            return Err(Problem::Declined);
        }
        _ => return Err(Problem::Unexpected),
    }
    let parts = parts(&candidate["content"]["parts"])?.iter();
    let text = parts.filter(|part| part["thought"] != true);
    Ok(text.filter_map(|part| part["text"].as_str()).collect())
}

fn problem(error: &Value) -> Option<Problem> {
    // A wrong key has the status 400, like a request that is wrong in itself.
    let details = error["details"].as_array();
    if details.is_some_and(|all| all.iter().any(|it| it["reason"] == "API_KEY_INVALID")) {
        return Some(Problem::WrongKey);
    }
    // The project has no billing where Google demands it.
    (error["status"] == "FAILED_PRECONDITION").then_some(Problem::Billing)
}
