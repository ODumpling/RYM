//! Lets a service on the internet apply a mode. Only for a mode whose user chose that service, and
//! with the user's own API key for it.
//!
//! "Cloud models" in README.md says what is sent. Never log a request, a reply or a key.

mod anthropic;
mod google;
pub mod http;
mod key;
mod openai;
#[cfg(test)]
mod tests;

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use rym::computer;
use rym::context::{self, Place};
use rym::format::Provider;
use rym::mode::{CustomMode, Service};
use serde::Serialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use crate::formatting::Prompt;
use crate::modes::Modes;
use crate::platform::sheet;
use http::{Failure, Reply};
use key::{Item, Key};

/// Emitted to every window with the new [`View`] of each service.
const EVENT: &str = "cloud";

/// The most that a model may write, with its thinking. Far more than a dictation needs.
const MAX_TOKENS: u32 = 16_000;

/// How the keys of each service start, apart from older ones of OpenAI, whose start is too short.
const KEYS: [(Service, &str); 5] = [
    (Service::Anthropic, "sk-ant-"),
    (Service::OpenAi, "sk-proj-"),
    (Service::OpenAi, "sk-svcacct-"),
    (Service::Google, "AIzaSy"),
    (Service::Google, "AQ.Ab8"),
];

/// How long the check of a key may take.
const CHECK: Duration = Duration::from_secs(15);

/// What differs between the services. Each has one in its own file.
pub struct Api {
    pub name: &'static str,
    /// The name of the model for the user.
    model: &'static str,
    url: &'static str,
    /// The path that writes a text, and the one that only tells whether the model is there.
    write: &'static str,
    check: &'static str,
    /// The name of the item in the keychain.
    item: &'static str,
    /// Where the user manages the account, and the address to make a key.
    pub console: &'static str,
    pub keys: &'static str,
    pub placeholder: &'static str,
    /// What can help if the service refuses a request, or a key.
    advice: &'static str,
    key_advice: &'static str,
    headers: fn(&str) -> Vec<(&'static str, String)>,
    /// The whole body of a request.
    message: fn(&Prompt) -> Value,
    /// The text in a successful reply.
    written: fn(&Value) -> Result<String, Problem>,
    /// What the `error` in a reply tells, if the status alone would say something else.
    problem: fn(&Value) -> Option<Problem>,
}

fn api(service: Service) -> &'static Api {
    match service {
        Service::Anthropic => &anthropic::API,
        Service::OpenAi => &openai::API,
        Service::Google => &google::API,
    }
}

/// A service, or what stands in for it in the tests.
struct Endpoint {
    service: Service,
    api: &'static Api,
    url: String,
    /// The name of the item in the keychain.
    item: String,
}

impl Endpoint {
    /// The tests set `RYM_CLOUD_URL` to a server on this Mac, for all services. It gets the keys of
    /// other items, so the user's own keys go only to their services, whatever the variable says.
    fn new(service: Service, url: Option<&str>) -> Result<Self> {
        let api = api(service);
        let Some(url) = url else {
            return Ok(Self {
                service,
                api,
                url: api.url.into(),
                item: api.item.into(),
            });
        };
        let port = url.strip_prefix("http://127.0.0.1:");
        ensure!(
            port.is_some_and(|port| port.parse::<u16>().is_ok()),
            "RYM_CLOUD_URL must be http://127.0.0.1 with a port."
        );
        Ok(Self {
            service,
            api,
            url: url.into(),
            item: format!("{}-test", api.item),
        })
    }

    fn current(service: Service) -> Result<Self> {
        let url = std::env::var_os("RYM_CLOUD_URL");
        let url = url.map(|url| url.to_string_lossy().into_owned());
        Self::new(service, url.as_deref())
    }

    /// Whether it may get this key. The stand-in must not get a real one, and no service one of
    /// another.
    fn takes(&self, key: &Key) -> bool {
        let key = key.expose();
        if self.url != self.api.url {
            return key.starts_with("test-");
        }
        let mut others = KEYS.iter().filter(|(service, _)| *service != self.service);
        !others.any(|(_, start)| key.starts_with(start))
    }

    /// Reads the key each time, so that one that was removed is not used again.
    fn key(&self) -> Result<Key> {
        let key = Item(&self.item).read()?.filter(|key| self.takes(key));
        let name = self.api.name;
        key.with_context(|| format!("RYM has no API key for {name}. Add one in Settings."))
    }
}

fn has_key(service: Service) -> bool {
    Endpoint::current(service).is_ok_and(|endpoint| Item(&endpoint.item).exists())
}

/// Has the service apply the mode of a take.
pub fn provider(app: &AppHandle, service: Service, mode: CustomMode) -> Provider {
    let app = app.clone();
    provider_with(
        service,
        mode,
        move || {
            let endpoint = Endpoint::current(service)?;
            let key = endpoint.key()?;
            Ok((endpoint.url, key))
        },
        move |mode, context| {
            // Nobody can change the mode while RYM looks for the key.
            let modes = app.state::<Modes>();
            let modes = modes.current();
            modes.may_send(service, mode, context) && has_key(service)
        },
    )
}

/// `may_send` is asked last, because the user can change the mode or remove the key at any time.
fn provider_with(
    service: Service,
    mode: CustomMode,
    access: impl FnOnce() -> Result<(String, Key)> + Send + 'static,
    may_send: impl FnOnce(&CustomMode, &context::Context) -> bool + Send + 'static,
) -> Provider {
    Provider::new(Place::Remote(service), move |request| {
        let api = api(service);
        let (url, key) = access()?;
        let prompt = Prompt::new(&mode, &request.transcript, &request.context);
        let body = (api.message)(&prompt).to_string();
        // The user can have copied one to add it to RYM.
        ensure!(
            !body.contains(key.expose()) && !KEYS.iter().any(|(_, start)| body.contains(start)),
            "An API key is in the text for this mode, so RYM sent nothing."
        );
        let mut allowed = true;
        let reply = send(
            api,
            &format!("{url}{}", api.write),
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
        let text = reply.and_then(|reply| {
            let reply = serde_json::from_slice(&reply.body).or(Err(Problem::Unexpected))?;
            (api.written)(&reply)
        });
        text.map_err(|problem| problem.of(api))
    })
}

/// Each part of the conversation, with `other` as the role of the model.
fn turns(prompt: &Prompt, other: &str, turn: impl Fn(&str, &str) -> Value) -> Vec<Value> {
    let examples = prompt.examples.iter();
    let examples =
        examples.flat_map(|(request, answer)| [turn("user", request), turn(other, answer)]);
    let last = turn("user", &prompt.request);
    examples.chain([last]).collect()
}

/// A turn for the services that want it like this.
fn turn(role: &str, text: &str) -> Value {
    json!({"role": role, "content": text})
}

fn parts(reply: &Value) -> Result<&Vec<Value>, Problem> {
    reply.as_array().ok_or(Problem::Unexpected)
}

/// Whether the service accepts the key. Sends no text of the user.
fn check(api: &Api, url: &str, key: &Key, cancelled: impl Fn() -> bool) -> Result<(), Problem> {
    send(
        api,
        &format!("{url}{}", api.check),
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
    api: &Api,
    url: &str,
    key: &Key,
    json: Option<Vec<u8>>,
    patience: Duration,
    may_send: impl FnOnce() -> bool,
    cancelled: impl Fn() -> bool,
) -> Result<Reply, Problem> {
    let headers = (api.headers)(key.expose());
    let reply = http::send(url, &headers, json, patience, may_send, cancelled)?;
    if reply.status == 200 {
        return Ok(reply);
    }
    let body: Value = serde_json::from_slice(&reply.body).unwrap_or_default();
    Err((api.problem)(&body["error"]).unwrap_or(Problem::with(reply.status)))
}

/// Why there is no answer. Nothing of what the service wrote is in it, because that can quote the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Problem {
    Connection(Failure),
    Refused,
    WrongKey,
    Billing,
    NotAllowed,
    NoModel,
    TooLong,
    TooMany,
    NoCredit,
    Trouble,
    Declined,
    Unexpected,
}

impl From<Failure> for Problem {
    fn from(failure: Failure) -> Self {
        Self::Connection(failure)
    }
}

impl Problem {
    fn with(status: u16) -> Self {
        match status {
            400 => Self::Refused,
            401 => Self::WrongKey,
            402 => Self::Billing,
            403 => Self::NotAllowed,
            404 => Self::NoModel,
            413 => Self::TooLong,
            429 => Self::TooMany,
            500..600 => Self::Trouble,
            _ => Self::Unexpected,
        }
    }

    /// What to tell the user about this problem of a service.
    fn of(self, api: &Api) -> anyhow::Error {
        let Api {
            name,
            model,
            console,
            advice,
            key_advice,
            ..
        } = api;
        match self {
            Self::Connection(Failure::Cancelled) => {
                anyhow!("The request to {name} was cancelled.")
            }
            Self::Connection(Failure::TimedOut) => anyhow!("{name} took too long to answer."),
            Self::Connection(Failure::Unreachable) => {
                anyhow!("RYM cannot reach {name}. Check your internet connection.")
            }
            Self::Connection(Failure::Insecure) => {
                anyhow!("RYM cannot make a secure connection to {name}.")
            }
            Self::Connection(Failure::Broken) => anyhow!("The connection to {name} broke."),
            Self::Refused => anyhow!("{name} refused the request.{advice}"),
            Self::WrongKey => anyhow!("{name} does not accept your API key.{key_advice}"),
            Self::Billing => anyhow!("{name} has a problem with your billing. Check {console}."),
            Self::NotAllowed => anyhow!(
                "Your API key does not have permission for this request, or {name} does not serve \
                 your country."
            ),
            Self::NoModel => anyhow!("Your API key does not have access to {model}."),
            Self::TooLong => anyhow!("The text is too long for {model}."),
            Self::TooMany => anyhow!(
                "You have reached a limit of {name}. Try again in a minute, or check your limits in \
                 {console}."
            ),
            Self::NoCredit => anyhow!(
                "Your {name} account has no credit left, or has reached its spend limit. Check \
                 {console}."
            ),
            Self::Trouble => anyhow!("{name} has a problem at the moment. Try again later."),
            Self::Declined => anyhow!("{model} declined to write this text."),
            Self::Unexpected => anyhow!("{name} sent an answer that RYM does not understand."),
        }
    }
}

/// What Settings knows about the key of each service.
#[derive(Default)]
pub struct Cloud([Account; Service::ALL.len()]);

impl Cloud {
    fn of(&self, service: Service) -> &Account {
        &self.0[service as usize]
    }
}

#[derive(Default)]
struct Account {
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
    service: Service,
    #[serde(rename = "hasKey")]
    has_key: bool,
    model: &'static str,
    #[serde(flatten)]
    status: Status,
}

#[tauri::command]
pub fn cloud(app: AppHandle) -> Vec<View> {
    view(&app)
}

/// Asks for a key, and keeps it unless the service says that it is wrong.
#[tauri::command]
pub fn enter_cloud_key(window: WebviewWindow, service: Service) {
    let app = window.app_handle().clone();
    let asked = sheet::ask(&window, api(service), move |typed| {
        let Some(key) = Key::parse(&typed) else {
            begin(&app, service, false);
            return finish(&app, service, None, "That is not an API key.".into());
        };
        let turn = begin(&app, service, true);
        let app = app.clone();
        thread::spawn(move || {
            let note = replace(&app, service, turn, &key);
            finish(
                &app,
                service,
                Some(turn),
                note.unwrap_or_else(|error| error.to_string()),
            );
        });
    });
    if let Err(error) = asked {
        eprintln!("{error:#}");
    }
}

fn replace(app: &AppHandle, service: Service, turn: u64, key: &Key) -> Result<String> {
    let cloud = app.state::<Cloud>();
    let account = cloud.of(service);
    let outdated = || account.turn.load(Ordering::SeqCst) != turn;
    let endpoint = Endpoint::current(service)?;
    let Endpoint { api, url, item, .. } = &endpoint;
    ensure!(
        endpoint.takes(key),
        if *url == api.url {
            "This is an API key for another service, so RYM did not use it."
        } else {
            "With RYM_CLOUD_URL, RYM takes only a key that starts with test-."
        }
    );
    let checked = check(api, url, key, outdated);
    let _writing = account.writing.lock().unwrap();
    // OpenAI can forbid a key to look up models, and still let it write. That is not certain, so such
    // a key never replaces another one.
    let may_write = service == Service::OpenAi
        && checked == Err(Problem::NotAllowed)
        && matches!(Item(item).read(), Ok(None));
    if let Err(problem @ (Problem::WrongKey | Problem::NotAllowed)) = checked
        && !may_write
    {
        bail!("{} RYM did not save the key.", problem.of(api));
    }
    if !outdated() {
        Item(item).save(key)?;
    }
    Ok(match checked {
        Ok(()) => accepted(api),
        Err(problem) => {
            let problem = problem.of(api);
            format!("RYM saved the API key but could not check it. {problem}")
        }
    })
}

/// The check only looks up the model, so it does not show that the key may write.
fn accepted(api: &Api) -> String {
    format!("{} accepts the API key.", api.name)
}

#[tauri::command]
pub fn check_cloud_key(app: AppHandle, service: Service) {
    let turn = begin(&app, service, true);
    thread::spawn(move || {
        let cloud = app.state::<Cloud>();
        let outdated = || cloud.of(service).turn.load(Ordering::SeqCst) != turn;
        let checked = Endpoint::current(service).and_then(|endpoint| {
            let (api, key) = (endpoint.api, endpoint.key()?);
            check(api, &endpoint.url, &key, outdated).map_err(|problem| problem.of(api))
        });
        let note = checked.map_or_else(|error| error.to_string(), |()| accepted(api(service)));
        finish(&app, service, Some(turn), note);
    });
}

/// Removes the key, if the user confirms it.
#[tauri::command]
pub fn remove_cloud_key(window: WebviewWindow, service: Service) {
    let app = window.app_handle().clone();
    let Api { name, console, .. } = api(service);
    app.dialog()
        .message(format!(
            "Modes that use {name} stop working until you add another key. To make this key \
             useless everywhere, also delete it in {console}."
        ))
        .title(format!(
            "Remove the API key for {name} from {}?",
            computer!()
        ))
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
            let turn = begin(&app, service, false);
            thread::spawn(move || {
                let cloud = app.state::<Cloud>();
                let writing = cloud.of(service).writing.lock().unwrap();
                let removed =
                    Endpoint::current(service).and_then(|endpoint| Item(&endpoint.item).delete());
                drop(writing);
                let note = removed.map_or_else(|error| error.to_string(), |()| "Removed.".into());
                finish(&app, service, Some(turn), note);
            });
        });
}

/// Ends the check before it.
fn begin(app: &AppHandle, service: Service, checking: bool) -> u64 {
    let cloud = app.state::<Cloud>();
    let account = cloud.of(service);
    let turn = account.turn.fetch_add(1, Ordering::SeqCst) + 1;
    let note = None;
    *account.status.lock().unwrap() = Status { checking, note };
    publish(app);
    turn
}

fn finish(app: &AppHandle, service: Service, turn: Option<u64>, note: String) {
    let cloud = app.state::<Cloud>();
    let account = cloud.of(service);
    let mut status = account.status.lock().unwrap();
    if turn.is_none_or(|turn| turn == account.turn.load(Ordering::SeqCst)) {
        *status = Status {
            checking: false,
            note: Some(note),
        };
    }
    drop(status);
    publish(app);
}

fn view(app: &AppHandle) -> Vec<View> {
    let cloud = app.state::<Cloud>();
    let view = |service| View {
        service,
        has_key: has_key(service),
        model: api(service).model,
        status: cloud.of(service).status.lock().unwrap().clone(),
    };
    Service::ALL.map(view).into()
}

/// Shows the state at the time the main thread gets to it, so the last change always wins.
fn publish(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = handle.emit(EVENT, view(&handle));
    });
}
