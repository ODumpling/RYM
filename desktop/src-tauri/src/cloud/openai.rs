//! GPT, through the Responses API of OpenAI.

use serde_json::{Value, json};

use super::{Api, MAX_TOKENS, Problem, parts, turn, turns};
use crate::formatting::Prompt;

const MODEL: &str = "gpt-6-luna";

pub const API: Api = Api {
    name: "OpenAI",
    model: "GPT-6 Luna",
    url: "https://api.openai.com",
    write: "/v1/responses",
    check: "/v1/models/gpt-6-luna",
    item: "io.github.odumpling.rym.openai",
    console: "the OpenAI Platform",
    keys: "platform.openai.com",
    placeholder: "sk-proj-…",
    advice: "",
    key_advice: " A restricted key must be allowed to write responses, and to read models for the test.",
    headers: |key| vec![("Authorization", format!("Bearer {key}"))],
    message,
    written,
    problem,
};

fn message(prompt: &Prompt) -> Value {
    json!({
        "model": MODEL,
        "max_output_tokens": MAX_TOKENS,
        "reasoning": {"effort": "low"},
        // Otherwise OpenAI keeps the answer so that a later request can refer to it.
        "store": false,
        "instructions": prompt.task,
        "input": turns(prompt, "assistant", turn),
    })
}

fn written(reply: &Value) -> Result<String, Problem> {
    let reason = &reply["incomplete_details"]["reason"];
    match reply["status"].as_str() {
        Some("completed") => {}
        Some("incomplete") if reason == "max_output_tokens" => return Err(Problem::TooLong),
        Some("incomplete") if reason == "content_filter" => return Err(Problem::Declined),
        _ => return Err(Problem::Unexpected),
    }
    let mut text = String::new();
    let output = parts(&reply["output"])?.iter();
    for message in output.filter(|item| item["type"] == "message") {
        for part in parts(&message["content"])? {
            match part["type"].as_str() {
                Some("output_text") => text += part["text"].as_str().unwrap_or_default(),
                Some("refusal") => return Err(Problem::Declined),
                _ => {}
            }
        }
    }
    Ok(text)
}

fn problem(error: &Value) -> Option<Problem> {
    match error["code"].as_str().unwrap_or_default() {
        "context_length_exceeded" => Some(Problem::TooLong),
        "credit_balance_exhausted" | "organization_usage_limit_exceeded" => Some(Problem::NoCredit),
        code if code.ends_with("_spend_limit_exceeded") => Some(Problem::NoCredit),
        _ => (error["type"] == "insufficient_quota").then_some(Problem::NoCredit),
    }
}
