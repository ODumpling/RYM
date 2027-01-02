//! Lets Claude, the service of Anthropic, apply a mode. Only for a mode whose user chose that, and with
//! the user's own API key.
//!
//! "Anthropic" in README.md says what is sent. Never log a request, a reply or the key.

pub mod http;
mod key;
#[cfg(test)]
mod tests;

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use rym::computer;
use rym::context::{self, Place};
use rym::format::Provider;
use rym::mode::CustomMode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use crate::formatting::Prompt;
use crate::modes::Modes;
use crate::platform::sheet;
use http::{Failure, Reply};
use key::{Item, Key};

/// Emitted to every window with the new [`View`].
const EVENT: &str = "cloud";

const URL: &str = "https://api.anthropic.com";
const VERSION: &str = "2026-10-21";
const MODEL: &str = "claude-haiku-5-5";
const MODEL_NAME: &str = "Claude Haiku 5.5";

/// The most that Claude may write, with its thinking. Far more than a dictation needs.
const MAX_TOKENS: u32 = 16_000;

/// How long the check of a key may take.
const CHECK: Duration = Duration::from_secs(15);

/// The service, or what stands in for it in the tests.
#[derive(Clone)]
struct Service {
    url: String,
    /// The name of the item in the keychain.
    item: &'static str,
}

impl Service {
    /// The tests set `RYM_CLOUD_URL` to a server on this Mac. It gets the key of another item, so the
    /// user's own key goes only to Anthropic, whatever the variable says.
    fn new(url: Option<&str>) -> Result<Self> {
        let Some(url) = url else {
            return Ok(Self {
                url: URL.into(),
                item: "io.github.odumpling.rym.anthropic",
            });
        };
        let port = url.strip_prefix("http://127.0.0.1:");
        ensure!(
            port.is_some_and(|port| port.parse::<u16>().is_ok()),
            "RYM_CLOUD_URL must be http://127.0.0.1 with a port."
        );
        Ok(Self {
            url: url.into(),
            item: "io.github.odumpling.rym.anthropic-test",
        })
    }

    fn current() -> Result<Self> {
        let url = std::env::var_os("RYM_CLOUD_URL");
        Self::new(url.map(|url| url.to_string_lossy().into_owned()).as_deref())
    }

    /// Whether the service may get this key. The stand-in must not get a real one.
    fn takes(&self, key: &Key) -> bool {
        self.url == URL || key.expose().starts_with("test-")
    }

    /// Reads the key each time, so that one that was removed is not used again.
    fn key(&self) -> Result<Key> {
        let key = Item(self.item).read()?.filter(|key| self.takes(key));
        key.context("RYM has no API key for Anthropic. Add one in Settings.")
    }
}

/// Has Claude apply the mode of a take.
pub fn provider(app: &AppHandle, mode: CustomMode) -> Provider {
    let app = app.clone();
    provider_with(
        mode,
        || {
            let service = Service::current()?;
            let key = service.key()?;
            Ok((service.url, key))
        },
        move |mode, context| {
            // Nobody can change the mode while RYM looks for the key.
            let modes = app.state::<Modes>();
            let modes = modes.current();
            modes.may_send(mode, context)
                && Service::current().is_ok_and(|service| Item(service.item).exists())
        },
    )
}

/// `may_send` is asked last, because the user can change the mode or remove the key at any time.
fn provider_with(
    mode: CustomMode,
    access: impl FnOnce() -> Result<(String, Key)> + Send + 'static,
    may_send: impl FnOnce(&CustomMode, &context::Context) -> bool + Send + 'static,
) -> Provider {
    Provider::new(Place::Remote, move |request| {
        let (url, key) = access()?;
        let prompt = Prompt::new(&mode, &request.transcript, &request.context);
        let body = message(&prompt);
        // The user can have copied one to add it to RYM.
        ensure!(
            !body.contains(key.expose()) && !body.contains("sk-ant-"),
            "An API key is in the text for this mode, so RYM sent nothing."
        );
        let mut allowed = true;
        let reply = send(
            &format!("{url}/v1/messages"),
            &key,
            Some(body.into_bytes()),
            request.time_left(),
            || {
                allowed = may_send(&mode, &request.context);
                allowed
            },
            || request.is_cancelled(),
        );
        ensure!(
            allowed,
            "You changed what this mode may send, or removed the API key, so RYM sent nothing."
        );
        written(&reply?.body)
    })
}

/// The whole body of a request.
fn message(prompt: &Prompt) -> String {
    let user = |text: &str| json!({"role": "user", "content": text});
    let assistant = |text: &str| json!({"role": "assistant", "content": text});
    let mut messages = Vec::new();
    for (request, answer) in &prompt.examples {
        messages.extend([user(request), assistant(answer)]);
    }
    messages.push(user(&prompt.request));
    let body = json!({
        "model": MODEL,
        "max_tokens": MAX_TOKENS,
        // A person waits, and an edit needs little thought.
        "output_config": {"effort": "low"},
        "system": prompt.task,
        "messages": messages,
    });
    body.to_string()
}

/// The text in a successful reply.
fn written(body: &[u8]) -> Result<String> {
    #[derive(Deserialize)]
    struct Message {
        content: Vec<Block>,
        stop_reason: Option<String>,
    }
    #[derive(Deserialize)]
    struct Block {
        r#type: String,
        #[serde(default)]
        text: String,
    }
    // The error of `serde_json` can quote the reply.
    let Ok(message) = serde_json::from_slice::<Message>(body) else {
        bail!(UNEXPECTED);
    };
    match message.stop_reason.as_deref() {
        Some("end_turn") => {}
        Some("refusal") => bail!("Claude declined to write this text."),
        Some("max_tokens" | "model_context_window_exceeded") => {
            bail!("The text is too long for Claude.")
        }
        _ => bail!(UNEXPECTED),
    }
    let text = message.content.into_iter();
    let text = text.filter(|block| block.r#type == "text");
    Ok(text.map(|block| block.text).collect())
}

const UNEXPECTED: &str = "Anthropic sent an answer that RYM does not understand.";

/// Whether the service accepts the key. Sends no text of the user.
fn check(url: &str, key: &Key, cancelled: impl Fn() -> bool) -> Result<(), Problem> {
    send(
        &format!("{url}/v1/models/{MODEL}"),
        key,
        None,
        CHECK,
        || true,
        cancelled,
    )
    .map(drop)
}

/// Makes one attempt, because a second one could cost the user twice.
fn send(
    url: &str,
    key: &Key,
    json: Option<Vec<u8>>,
    patience: Duration,
    may_send: impl FnOnce() -> bool,
    cancelled: impl Fn() -> bool,
) -> Result<Reply, Problem> {
    let authorization = format!("Bearer {}", key.expose());
    let headers = [
        ("Authorization", authorization.as_str()),
        ("anthropic-version", VERSION),
    ];
    let reply = http::send(url, &headers, json, patience, may_send, cancelled)?;
    if reply.status == 200 {
        return Ok(reply);
    }
    Err(Problem::of(&reply))
}

/// Why there is no answer. Nothing of what Anthropic wrote is in it, because that can quote the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Problem {
    Connection(Failure),
    Refused,
    WrongKey,
    Payment,
    NotAllowed,
    NoModel,
    TooLong,
    TooMany,
    SpendLimit,
    Trouble,
    Unexpected,
}

impl From<Failure> for Problem {
    fn from(failure: Failure) -> Self {
        Self::Connection(failure)
    }
}

impl Problem {
    fn of(reply: &Reply) -> Self {
        match reply.status {
            400 => Self::Refused,
            401 => Self::WrongKey,
            402 => Self::Payment,
            403 => Self::NotAllowed,
            404 => Self::NoModel,
            413 => Self::TooLong,
            429 if is_spend_limit(&reply.body) => Self::SpendLimit,
            429 => Self::TooMany,
            500..600 => Self::Trouble,
            _ => Self::Unexpected,
        }
    }
}

/// Both this and too many requests at once have the status 429.
fn is_spend_limit(body: &[u8]) -> bool {
    let body: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    body["error"]["details"]["error_code"] == "enforced_spend_limit_reached"
}

impl std::error::Error for Problem {}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let text = match self {
            Self::Connection(Failure::Cancelled) => "The request to Anthropic was cancelled.",
            Self::Connection(Failure::TimedOut) => "Anthropic took too long to answer.",
            Self::Connection(Failure::Unreachable) => {
                "RYM cannot reach Anthropic. Check your internet connection."
            }
            Self::Connection(Failure::Insecure) => {
                "RYM cannot make a secure connection to Anthropic."
            }
            Self::Connection(Failure::Broken) => "The connection to Anthropic broke.",
            Self::Refused => {
                "Anthropic refused the request. In the Claude Console, check that your API key is \
                 for one workspace, and check your spend limit."
            }
            Self::WrongKey => "Anthropic does not accept your API key.",
            Self::Payment => "Anthropic has a problem with your payment. Check the Claude Console.",
            Self::NotAllowed => "Your API key does not have permission for this request.",
            Self::NoModel => {
                return write!(f, "Your API key does not have access to {MODEL_NAME}.");
            }
            Self::TooLong => "The text is too long for Claude.",
            Self::TooMany => "Anthropic gets too many requests from you. Try again in a minute.",
            Self::SpendLimit => "Your Anthropic account has reached its spend limit.",
            Self::Trouble => "Anthropic has a problem at the moment. Try again later.",
            Self::Unexpected => UNEXPECTED,
        };
        f.write_str(text)
    }
}

/// What Settings knows about the key.
#[derive(Default)]
pub struct Cloud {
    /// Counts what the user did with the key. A check that is not the last thing changes nothing.
    turn: AtomicU64,
    /// Whoever changes the key in the keychain has it.
    writing: Mutex<()>,
    status: Mutex<Status>,
}

#[derive(Clone, Default, Serialize)]
struct Status {
    checking: bool,
    note: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct View {
    #[serde(rename = "hasKey")]
    has_key: bool,
    model: &'static str,
    #[serde(flatten)]
    status: Status,
}

#[tauri::command]
pub fn cloud(app: AppHandle) -> View {
    view(&app)
}

/// Asks for a key, and keeps it unless Anthropic says that it is wrong.
#[tauri::command]
pub fn enter_cloud_key(window: WebviewWindow) {
    let app = window.app_handle().clone();
    let asked = sheet::ask(&window, move |typed| {
        let Some(key) = Key::parse(&typed) else {
            begin(&app, false);
            return finish(&app, None, "That is not an API key.".into());
        };
        let turn = begin(&app, true);
        let app = app.clone();
        thread::spawn(move || {
            let note = replace(&app, turn, &key);
            finish(
                &app,
                Some(turn),
                note.unwrap_or_else(|error| error.to_string()),
            );
        });
    });
    if let Err(error) = asked {
        eprintln!("{error:#}");
    }
}

fn replace(app: &AppHandle, turn: u64, key: &Key) -> Result<String> {
    let cloud = app.state::<Cloud>();
    let outdated = || cloud.turn.load(Ordering::SeqCst) != turn;
    let service = Service::current()?;
    ensure!(
        service.takes(key),
        "With RYM_CLOUD_URL, RYM takes only a key that starts with test-."
    );
    let checked = check(&service.url, key, outdated);
    if matches!(checked, Err(Problem::WrongKey | Problem::NotAllowed)) {
        bail!("Anthropic does not accept this API key, so RYM did not save it.");
    }
    let _writing = cloud.writing.lock().unwrap();
    if !outdated() {
        Item(service.item).save(key)?;
    }
    Ok(match checked {
        Ok(()) => WORKS.into(),
        Err(problem) => format!("RYM saved the API key but could not check it. {problem}"),
    })
}

const WORKS: &str = "The API key works.";

#[tauri::command]
pub fn check_cloud_key(app: AppHandle) {
    let turn = begin(&app, true);
    thread::spawn(move || {
        let cloud = app.state::<Cloud>();
        let outdated = || cloud.turn.load(Ordering::SeqCst) != turn;
        let checked = Service::current().and_then(|service| {
            let key = service.key()?;
            Ok(check(&service.url, &key, outdated)?)
        });
        let note = checked.map_or_else(|error| error.to_string(), |()| WORKS.into());
        finish(&app, Some(turn), note);
    });
}

/// Removes the key, if the user confirms it.
#[tauri::command]
pub fn remove_cloud_key(window: WebviewWindow) {
    let app = window.app_handle().clone();
    app.dialog()
        .message(
            "Modes that use Anthropic stop working until you add another key. To make this key \
             useless everywhere, also delete it in the Claude Console.",
        )
        .title(concat!("Remove the API key from ", computer!(), "?"))
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Remove Key".into(),
            "Cancel".into(),
        ))
        .parent(&window)
        .show(move |confirmed| {
            if !confirmed {
                return;
            }
            let turn = begin(&app, false);
            thread::spawn(move || {
                let cloud = app.state::<Cloud>();
                let writing = cloud.writing.lock().unwrap();
                let removed = Service::current().and_then(|service| Item(service.item).delete());
                drop(writing);
                let note = removed.map_or_else(|error| error.to_string(), |()| "Removed.".into());
                finish(&app, Some(turn), note);
            });
        });
}

/// Ends the check before it.
fn begin(app: &AppHandle, checking: bool) -> u64 {
    let cloud = app.state::<Cloud>();
    let turn = cloud.turn.fetch_add(1, Ordering::SeqCst) + 1;
    let note = None;
    *cloud.status.lock().unwrap() = Status { checking, note };
    publish(app);
    turn
}

fn finish(app: &AppHandle, turn: Option<u64>, note: String) {
    let cloud = app.state::<Cloud>();
    let mut status = cloud.status.lock().unwrap();
    if turn.is_none_or(|turn| turn == cloud.turn.load(Ordering::SeqCst)) {
        *status = Status {
            checking: false,
            note: Some(note),
        };
    }
    drop(status);
    publish(app);
}

fn view(app: &AppHandle) -> View {
    View {
        has_key: Service::current().is_ok_and(|service| Item(service.item).exists()),
        model: MODEL_NAME,
        status: app.state::<Cloud>().status.lock().unwrap().clone(),
    }
}

/// Shows the state at the time the main thread gets to it, so the last change always wins.
fn publish(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = handle.emit(EVENT, view(&handle));
    });
}
