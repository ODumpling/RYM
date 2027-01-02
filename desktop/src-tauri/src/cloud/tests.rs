//! Takes through a real engine, with a server on this Mac that writes down every request.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rym::audio::Clip;
use rym::context::{Access, Excerpt, Source, Sources};
use rym::engine::{Engine, Event, Stage};
use rym::format::Formatter;
use rym::mode::{CustomMode, Mode, ModelChoice};
use rym::paste::Delivery;

use super::*;
use crate::formatting;
use crate::modes::Current;

const LIMIT: Duration = Duration::from_secs(5);
const KEY: &str = "sk-ant-KEY-MARKER";
const QUOTE: &str = "SPOKEN SELECTED COPIED INSTRUCTIONS sk-ant-KEY-MARKER";

#[derive(Clone)]
enum Answer {
    Reply(u16, String),
    Redirect(String),
    /// Closes the connection after the request.
    Close,
    /// Says nothing until the other side closes the connection.
    Hang,
}

impl Answer {
    /// What the service replies with this text, next to parts that are not for the user.
    fn text(service: Service, text: &str) -> Self {
        Self::json(200, ended(service, END[service as usize], text))
    }

    fn json(status: u16, body: Value) -> Self {
        Self::Reply(status, body.to_string())
    }

    /// Like the services, which can repeat what they got.
    fn error(status: u16, mut error: Value) -> Self {
        error["message"] = QUOTE.into();
        Self::json(status, json!({"type": "error", "error": error}))
    }
}

/// How each service says that the text is whole.
const END: [&str; 3] = ["end_turn", "completed", "STOP"];

/// The reply of the service with this text, which it ended for this reason.
fn ended(service: Service, reason: &str, text: &str) -> Value {
    match service {
        Service::Anthropic => {
            let thinking = json!({"type": "thinking", "thinking": "HIDDEN", "signature": "x"});
            let content = json!([thinking, {"type": "text", "text": text}]);
            json!({"type": "message", "content": content, "stop_reason": reason})
        }
        Service::OpenAi => {
            let hidden = json!([{"type": "summary_text", "text": "HIDDEN"}]);
            let content = json!([{"type": "output_text", "text": text, "annotations": []}]);
            let output = json!([
                {"type": "reasoning", "summary": hidden},
                {"type": "message", "role": "assistant", "content": content},
            ]);
            match reason {
                "completed" | "failed" => json!({"status": reason, "output": output}),
                _ => json!({
                    "status": "incomplete",
                    "incomplete_details": {"reason": reason},
                    "output": output,
                }),
            }
        }
        Service::Google => {
            let parts = json!([{"text": "HIDDEN", "thought": true}, {"text": text}]);
            let content = json!({"role": "model", "parts": parts});
            json!({"candidates": [{"content": content, "finishReason": reason}]})
        }
    }
}

/// What the settings call it.
fn id(service: Service) -> &'static str {
    match service {
        Service::Anthropic => "anthropic",
        Service::OpenAi => "openai",
        Service::Google => "google",
    }
}

/// The start line and the headers, and the body.
type Asked = (String, String);

struct Server {
    url: String,
    asked: Arc<Mutex<Vec<Asked>>>,
    /// Gets a message when the other side closes a connection that hangs.
    closed: Receiver<()>,
}

impl Server {
    fn new(answer: Answer) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::<Mutex<Vec<Asked>>>::default();
        let (closing, closed) = channel();
        let log = asked.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let (mut stream, answer) = (stream.unwrap(), answer.clone());
                let (log, closing) = (log.clone(), closing.clone());
                thread::spawn(move || {
                    let Some(asked) = read(&mut stream) else {
                        return;
                    };
                    log.lock().unwrap().push(asked);
                    let (status, header, body) = match answer {
                        Answer::Reply(status, body) => (status, String::new(), body),
                        Answer::Redirect(to) => (307, format!("Location: {to}\r\n"), String::new()),
                        Answer::Close => return,
                        Answer::Hang => {
                            let _ = stream.read(&mut [0]);
                            let _ = closing.send(());
                            return;
                        }
                    };
                    let length = body.len();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status} X\r\n{header}Content-Type: application/json\r\n\
                         Set-Cookie: a=b\r\nContent-Length: {length}\r\n\r\n{body}"
                    );
                    // The next request on this connection, if there ever is one.
                    if let Some(asked) = read(&mut stream) {
                        log.lock().unwrap().push(asked);
                    }
                });
            }
        });
        Self { url, asked, closed }
    }

    fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }

    fn wait_for_request(&self) {
        let start = Instant::now();
        while self.asked().is_empty() {
            assert!(start.elapsed() < LIMIT, "no request");
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn read(stream: &mut TcpStream) -> Option<Asked> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        stream.read_exact(&mut byte).ok()?;
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap();
    let mut headers = head.lines().filter_map(|line| line.split_once(": "));
    let length = headers.find(|(name, _)| name.eq_ignore_ascii_case("content-length"));
    let mut body = vec![0; length.map_or(0, |(_, length)| length.parse().unwrap())];
    stream.read_exact(&mut body).ok()?;
    Some((head, String::from_utf8(body).unwrap()))
}

/// The settings with one mode, which the user can change during a take.
fn settings(model: &str, selected_text: &str, clipboard: &str) -> Current {
    let mode = json!({
        "id": "MODE-ID",
        "name": "MODE-NAME",
        "prompt": "INSTRUCTIONS",
        "examples": [{"spoken": "EXAMPLE-IN", "written": "EXAMPLE-OUT"}],
        "context": {"selected_text": selected_text, "clipboard": clipboard},
        "model": model,
    });
    serde_json::from_value(json!({"selected": "MODE-ID", "custom": [mode]})).unwrap()
}

struct Desk {
    engine: Engine,
    events: Receiver<Event>,
    pasted: Receiver<String>,
    /// What RYM read besides the voice.
    sources: Arc<Mutex<Vec<Source>>>,
}

impl Desk {
    /// `transcribing` and `key` run just before the transcript and the key are there.
    fn new(
        url: &str,
        settings: Current,
        transcribing: impl Fn(&Mutex<Current>) + Send + 'static,
        key: impl Fn(&Mutex<Current>) -> Option<Key> + Send + Sync + 'static,
    ) -> Self {
        Self::copied("COPIED", url, settings, transcribing, key)
    }

    fn copied(
        copied: &'static str,
        url: &str,
        settings: Current,
        transcribing: impl Fn(&Mutex<Current>) + Send + 'static,
        key: impl Fn(&Mutex<Current>) -> Option<Key> + Send + Sync + 'static,
    ) -> Self {
        let settings = Arc::new(Mutex::new(settings));
        let (active, chosen, now) = (settings.clone(), settings.clone(), settings.clone());
        let sources = Arc::<Mutex<Vec<Source>>>::default();
        let read = sources.clone();
        let (url, key) = (url.to_owned(), Arc::new(key));
        let cloud = move |service, mode: CustomMode| {
            let (url, key) = (url.clone(), key.clone());
            let (keys, sending) = (chosen.clone(), chosen.clone());
            provider_with(
                service,
                mode,
                move || Ok((url, key(&keys).context("There is no key.")?)),
                move |mode, context| {
                    let settings = sending.lock().unwrap();
                    settings.may_send(service, mode, context)
                },
            )
        };
        let local = |_| Provider::new(Place::Local, |_| bail!("The local model broke."));
        let formatter = Formatter {
            mode: Box::new(move || {
                let mode = active.lock().unwrap().default_mode();
                formatting::mode(mode)
            }),
            correct: Box::new(|text| text.replace("HEARD", "SPOKEN")),
            provider: Box::new(move |mode| match mode {
                Mode::Custom(mode) => formatting::choose(mode, local, &cloud),
                other => panic!("{other:?} needs no provider"),
            }),
            context: Arc::new(move |source| {
                read.lock().unwrap().push(source);
                Excerpt::new(match source {
                    Source::SelectedText => "SELECTED".into(),
                    Source::Clipboard => copied.into(),
                })
            }),
            consent: Box::new(move |mode| now.lock().unwrap().access(&mode.id)),
        };
        let clip = Clip::from_interleaved(&[0.0], 1, Clip::RATE).unwrap();
        let transcribe = move |_: &Clip| {
            transcribing(&settings);
            Ok("HEARD".to_owned())
        };
        let (paste, pasted) = channel();
        let aim = move || {
            let paste = paste.clone();
            move |text: &str| {
                paste.send(text.to_owned())?;
                Ok(Delivery::Confirmed)
            }
        };
        let (engine, events) = Engine::with_formatter(Box::new(clip), formatter, transcribe, aim);
        Self {
            engine,
            events,
            pasted,
            sources,
        }
    }

    fn simple(url: &str, settings: Current) -> Self {
        Self::new(url, settings, |_| {}, |_| Key::parse(KEY))
    }

    /// One take to its end, with all it pasted and the error it failed with.
    fn dictate(self) -> (Vec<String>, Option<String>) {
        self.engine.start();
        self.engine.stop();
        self.finish()
    }

    fn finish(self) -> (Vec<String>, Option<String>) {
        let mut problem = None;
        let mut heard = false;
        loop {
            match self.events.recv_timeout(LIMIT).unwrap() {
                Event::Transcribed { text, .. } => heard = text == "SPOKEN",
                Event::Failed { stage, error, .. } => {
                    assert_eq!(stage, Stage::Formatting);
                    problem = Some(format!("{error:#}"));
                    break;
                }
                Event::Cancelled { .. } | Event::Delivered { .. } => break,
                _ => {}
            }
        }
        // The user can copy it, whatever happened.
        assert!(heard);
        drop(self.engine);
        assert_eq!(self.events.iter().count(), 0);
        (self.pasted.iter().collect(), problem)
    }
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    let mut headers = head.lines().filter_map(|line| line.split_once(": "));
    let header = headers.find(|(header, _)| header.eq_ignore_ascii_case(name));
    header.map(|(_, value)| value)
}

/// The start line, the headers and the body that the service wants for this prompt.
fn expected(
    service: Service,
    prompt: &Prompt,
) -> (&'static str, Vec<(&'static str, String)>, Value) {
    let (example, answer) = &prompt.examples[0];
    assert!(example.contains("EXAMPLE-IN") && answer == "EXAMPLE-OUT");
    let messages = json!([
        {"role": "user", "content": example},
        {"role": "assistant", "content": answer},
        {"role": "user", "content": prompt.request},
    ]);
    let bearer = ("authorization", format!("Bearer {KEY}"));
    match service {
        Service::Anthropic => (
            "POST /v1/messages HTTP/1.1\r\n",
            vec![bearer, ("anthropic-version", "2026-10-21".into())],
            json!({
                "model": "claude-haiku-5-5",
                "max_tokens": 16000,
                "output_config": {"effort": "low"},
                "system": prompt.task,
                "messages": messages,
            }),
        ),
        Service::OpenAi => (
            "POST /v1/responses HTTP/1.1\r\n",
            vec![bearer],
            json!({
                "model": "gpt-6-luna",
                "max_output_tokens": 16000,
                "reasoning": {"effort": "low"},
                "store": false,
                "instructions": prompt.task,
                "input": messages,
            }),
        ),
        Service::Google => (
            "POST /v1beta/models/gemini-3.5-flash-lite:generateContent HTTP/1.1\r\n",
            vec![("x-goog-api-key", KEY.into())],
            json!({
                "systemInstruction": {"parts": [{"text": prompt.task}]},
                "contents": [
                    {"role": "user", "parts": [{"text": example}]},
                    {"role": "model", "parts": [{"text": answer}]},
                    {"role": "user", "parts": [{"text": prompt.request}]},
                ],
                "generationConfig": {
                    "maxOutputTokens": 16000,
                },
            }),
        ),
    }
}

#[test]
fn a_request_has_only_what_the_mode_may_send() {
    let sources = [
        ("off", "off"),
        ("local", "local"),
        ("remote", "local"),
        ("off", "remote"),
        ("remote", "remote"),
    ];
    let all = Service::ALL.map(|service| sources.map(|sources| (service, sources)));
    for (service, (selected_text, clipboard)) in all.into_iter().flatten() {
        let server = Server::new(Answer::text(service, " WRITTEN\n"));
        let desk = Desk::simple(&server.url, settings(id(service), selected_text, clipboard));
        let read = desk.sources.clone();
        assert_eq!(desk.dictate(), (vec!["WRITTEN".into()], None));

        let asked = server.asked();
        let [(head, body)] = &asked[..] else {
            panic!("{} requests", asked.len());
        };
        let context = Sources {
            selected_text: (selected_text == "remote").then(|| Excerpt::new("SELECTED".into())),
            clipboard: (clipboard == "remote").then(|| Excerpt::new("COPIED".into())),
        };
        let Mode::Custom(mode) = settings("off", "off", "off").default_mode() else {
            panic!("no mode");
        };
        let prompt = Prompt::new(&mode, "SPOKEN", &context);
        let (start, own_headers, expected) = expected(service, &prompt);

        assert!(head.starts_with(start), "{head}");
        let mut names: Vec<_> = head
            .lines()
            .filter_map(|line| line.split_once(": "))
            .map(|(name, _)| name.to_lowercase())
            .collect();
        names.sort();
        // macOS adds these by itself.
        names.retain(|name| !["accept-encoding", "connection"].contains(&name.as_str()));
        let mut expected_names = vec![
            "accept",
            "accept-language",
            "content-length",
            "content-type",
            "host",
            "user-agent",
        ];
        expected_names.extend(own_headers.iter().map(|(name, _)| name));
        expected_names.sort();
        assert_eq!(names, expected_names);
        for (name, value) in &own_headers {
            assert_eq!(header(head, name), Some(&**value));
        }
        assert_eq!(header(head, "accept-language"), Some("*"));
        assert_eq!(header(head, "user-agent"), Some("RYM"));

        // What macOS and the user would not expect in there.
        assert!(!body.contains(KEY) && !body.contains("MODE-") && !body.contains("HEARD"));
        assert_eq!(body.matches("SPOKEN").count(), 1);
        for (marker, access) in [("SELECTED", selected_text), ("COPIED", clipboard)] {
            assert_eq!(
                body.matches(marker).count(),
                usize::from(access == "remote")
            );
        }
        let remote = [selected_text, clipboard].map(|access| usize::from(access == "remote"));
        assert_eq!(read.lock().unwrap().len(), remote.iter().sum::<usize>());

        // The rest is the prompt, and nothing else.
        assert_eq!(serde_json::from_str::<Value>(body).unwrap(), expected);
    }
}

#[test]
fn plain_and_no_model_and_a_local_one_that_fails_send_nothing() {
    let server = Server::new(Answer::text(Service::Anthropic, "WRITTEN"));
    let mut plain = settings("anthropic", "remote", "remote");
    plain.selected = "plain".into();
    for settings in [plain, settings("off", "remote", "remote")] {
        let desk = Desk::simple(&server.url, settings);
        let read = desk.sources.clone();
        assert_eq!(desk.dictate(), (vec!["SPOKEN".into()], None));
        assert!(read.lock().unwrap().is_empty());
    }
    let desk = Desk::simple(&server.url, settings("local", "remote", "remote"));
    let problem = Some("The local model broke.".into());
    assert_eq!(desk.dictate(), (vec![], problem));
    assert!(server.asked().is_empty());
}

/// The user changes the mode while the take is transcribed, and as late as when RYM has the key.
#[test]
fn what_the_user_takes_back_during_a_take_is_not_sent() {
    let all = || settings("anthropic", "remote", "remote");
    let deleted = |settings: &mut Current| settings.custom.clear();
    let off = |settings: &mut Current| settings.custom[0].model = ModelChoice::Off;
    let local = |settings: &mut Current| settings.custom[0].model = ModelChoice::Local;
    for change in [deleted, off, local] {
        for late in [false, true] {
            let server = Server::new(Answer::text(Service::Anthropic, "WRITTEN"));
            let desk = Desk::new(
                &server.url,
                all(),
                move |settings| {
                    if !late {
                        change(&mut settings.lock().unwrap());
                    }
                },
                move |settings| {
                    change(&mut settings.lock().unwrap());
                    Key::parse(KEY)
                },
            );
            let (pasted, problem) = desk.dictate();
            assert!(pasted.is_empty());
            assert!(problem.unwrap().contains("sent nothing"));
            assert!(server.asked().is_empty());
        }
    }

    // Before the provider runs, only the source is left out. After that, there is no request.
    let not_the_clipboard = |settings: &Mutex<Current>| {
        settings.lock().unwrap().custom[0].context.clipboard = Access::Local;
    };
    let server = Server::new(Answer::text(Service::Anthropic, "WRITTEN"));
    let desk = Desk::new(&server.url, all(), not_the_clipboard, |_| Key::parse(KEY));
    assert_eq!(desk.dictate(), (vec!["WRITTEN".into()], None));
    let asked = server.asked();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].1.contains("SELECTED") && !asked[0].1.contains("COPIED"));

    let server = Server::new(Answer::text(Service::Anthropic, "WRITTEN"));
    let desk = Desk::new(
        &server.url,
        all(),
        |_| {},
        move |settings| {
            not_the_clipboard(settings);
            Key::parse(KEY)
        },
    );
    assert!(desk.dictate().0.is_empty());
    assert!(server.asked().is_empty());
}

/// The user allowed the other service to have everything, but not this one any more.
#[test]
fn a_switch_to_another_service_during_a_take_sends_nothing() {
    for (from, to) in Service::ALL.iter().flat_map(|from| {
        let others = Service::ALL.iter().filter(move |to| *to != from);
        others.map(move |to| (*from, *to))
    }) {
        for late in [false, true] {
            let server = Server::new(Answer::text(from, "WRITTEN"));
            let switch = move |now: &Mutex<Current>| {
                *now.lock().unwrap() = settings(id(to), "remote", "remote");
            };
            let desk = Desk::new(
                &server.url,
                settings(id(from), "remote", "remote"),
                move |now| {
                    if !late {
                        switch(now);
                    }
                },
                move |now| {
                    switch(now);
                    Key::parse(KEY)
                },
            );
            let (pasted, problem) = desk.dictate();
            assert!(pasted.is_empty());
            assert!(problem.unwrap().contains("sent nothing"));
            assert!(server.asked().is_empty(), "{from:?} to {to:?}");
        }
    }
}

#[test]
fn a_mode_that_gets_the_service_during_a_take_sends_nothing_yet() {
    let server = Server::new(Answer::text(Service::Anthropic, "WRITTEN"));
    let desk = Desk::new(
        &server.url,
        settings("off", "local", "local"),
        |now| *now.lock().unwrap() = settings("anthropic", "remote", "remote"),
        |_| Key::parse(KEY),
    );
    assert_eq!(desk.dictate(), (vec!["SPOKEN".into()], None));
    assert!(server.asked().is_empty());
}

#[test]
fn without_a_key_there_is_no_request() {
    let server = Server::new(Answer::text(Service::Anthropic, "WRITTEN"));
    let desk = Desk::new(
        &server.url,
        settings("anthropic", "off", "off"),
        |_| {},
        |_| None,
    );
    let (pasted, problem) = desk.dictate();
    assert_eq!(
        (pasted.len(), problem.as_deref()),
        (0, Some("There is no key."))
    );
    assert!(server.asked().is_empty());
}

/// Those whose reply is not the same at every service.
fn failures(service: Service) -> Vec<(Answer, &'static str)> {
    let stopped = |reason| Answer::json(200, ended(service, reason, "HALF"));
    match service {
        Service::Anthropic => {
            let limit = json!({"details": {"error_code": "enforced_spend_limit_reached"}});
            vec![
                (Answer::error(400, json!({})), "for one workspace"),
                (Answer::error(429, limit), "spend limit"),
                (stopped("refusal"), "declined"),
                (stopped("max_tokens"), "too long"),
                (stopped("pause_turn"), "does not understand"),
            ]
        }
        Service::OpenAi => {
            let code = |status, code| Answer::error(status, json!({"code": code}));
            let quota = json!({"type": "insufficient_quota", "code": null});
            let refusal = json!([{"type": "refusal", "refusal": QUOTE}]);
            let refusal = json!([{"type": "message", "content": refusal}]);
            let refusal = json!({"status": "completed", "output": refusal});
            vec![
                (code(401, "invalid_api_key"), "does not accept your API key"),
                (code(400, "context_length_exceeded"), "too long"),
                (
                    code(429, "rate_limit_exceeded"),
                    "You have reached a limit of OpenAI",
                ),
                (code(429, "slow_down"), "You have reached a limit of OpenAI"),
                (Answer::error(429, quota), "no credit"),
                (code(429, "credit_balance_exhausted"), "no credit"),
                (code(429, "project_spend_limit_exceeded"), "spend limit"),
                (
                    code(429, "organization_usage_limit_exceeded"),
                    "spend limit",
                ),
                (Answer::json(200, refusal), "declined"),
                (stopped("content_filter"), "declined"),
                (stopped("max_output_tokens"), "too long"),
                (stopped("other"), "does not understand"),
                (stopped("failed"), "does not understand"),
            ]
        }
        Service::Google => {
            let billing = json!({"status": "FAILED_PRECONDITION"});
            let blocked = json!({"promptFeedback": {"blockReason": "SAFETY"}});
            vec![
                (
                    Answer::error(400, wrong_google_key()),
                    "does not accept your API key",
                ),
                (Answer::error(400, billing), "billing"),
                (Answer::json(200, blocked), "declined"),
                (Answer::json(200, json!({})), "does not understand"),
                (stopped("SAFETY"), "declined"),
                (stopped("RECITATION"), "declined"),
                (stopped("BLOCKLIST"), "declined"),
                (stopped("PROHIBITED_CONTENT"), "declined"),
                (stopped("SPII"), "declined"),
                (stopped("MAX_TOKENS"), "too long"),
                (stopped("OTHER"), "does not understand"),
            ]
        }
    }
}

/// Google says this with the status 400.
fn wrong_google_key() -> Value {
    json!({
        "status": "INVALID_ARGUMENT",
        "details": [{"reason": "API_KEY_INVALID"}, {"locale": "en-US"}],
    })
}

/// Every failure is one request, pastes nothing and quotes nothing.
#[test]
fn a_failure_is_not_repeated_and_not_quoted() {
    for service in Service::ALL {
        let (name, model) = (api(service).name, api(service).model);
        let elsewhere = Server::new(Answer::text(service, "ELSEWHERE"));
        let status = |status| Answer::error(status, json!({"status": "X", "code": "x"}));
        let redirect = Answer::Redirect(elsewhere.url.clone());
        let common = [
            (status(400), format!("{name} refused the request")),
            (status(401), format!("{name} does not accept your API key")),
            (
                status(402),
                format!("{name} has a problem with your billing"),
            ),
            (status(403), "permission".into()),
            (status(404), format!("does not have access to {model}")),
            (status(413), format!("too long for {model}")),
            (status(429), format!("You have reached a limit of {name}")),
            (status(500), format!("{name} has a problem at the moment")),
            (status(503), format!("{name} has a problem at the moment")),
            (status(529), format!("{name} has a problem at the moment")),
            (
                redirect,
                format!("{name} sent an answer that RYM does not understand"),
            ),
            (
                Answer::Reply(200, "SPOKEN {".into()),
                "does not understand".into(),
            ),
            (Answer::Close, format!("connection to {name} broke")),
            (Answer::text(service, " \n"), "returned no text".into()),
        ];
        let own = failures(service).into_iter();
        let own = own.map(|(answer, expected)| (answer, expected.to_owned()));
        for (answer, expected) in common.into_iter().chain(own) {
            let server = Server::new(answer);
            let desk = Desk::simple(&server.url, settings(id(service), "remote", "remote"));
            let (pasted, problem) = desk.dictate();
            let problem = problem.expect(&expected);
            assert!(problem.contains(&expected), "{problem}, not {expected}");
            for marker in [
                "SPOKEN",
                "SELECTED",
                "COPIED",
                "INSTRUCTIONS",
                "MARKER",
                "HALF",
                "HIDDEN",
            ] {
                assert!(!problem.contains(marker), "{problem}");
            }
            assert!(pasted.is_empty());
            assert_eq!(server.asked().len(), 1, "{expected}");
        }
        assert!(elsewhere.asked().is_empty());
    }

    let gone = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", gone.local_addr().unwrap());
    drop(gone);
    let desk = Desk::simple(&url, settings("anthropic", "off", "off"));
    assert!(desk.dictate().1.unwrap().contains("cannot reach"));
}

#[test]
fn escape_ends_the_request_at_once_or_before_it_is_sent() {
    let server = Server::new(Answer::Hang);
    let desk = Desk::simple(&server.url, settings("anthropic", "off", "off"));
    desk.engine.start();
    desk.engine.stop();
    server.wait_for_request();
    let start = Instant::now();
    desk.engine.cancel();
    server.closed.recv_timeout(LIMIT).unwrap();
    assert!(start.elapsed() < Duration::from_millis(500));
    assert_eq!(desk.finish(), (Vec::new(), None));
    assert_eq!(server.asked().len(), 1);

    // While RYM reads the key.
    let server = Server::new(Answer::text(Service::Anthropic, "WRITTEN"));
    let ((reading, reads), (go, goes)) = (channel(), channel());
    let goes = Mutex::new(goes);
    let (returned, returns) = channel();
    let desk = Desk::new(
        &server.url,
        settings("anthropic", "off", "off"),
        |_| {},
        move |_| {
            reading.send(()).unwrap();
            goes.lock().unwrap().recv().unwrap();
            returned.send(()).unwrap();
            Key::parse(KEY)
        },
    );
    desk.engine.start();
    desk.engine.stop();
    reads.recv_timeout(LIMIT).unwrap();
    desk.engine.cancel();
    assert_eq!(desk.finish(), (Vec::new(), None));
    go.send(()).unwrap();
    returns.recv_timeout(LIMIT).unwrap();
    thread::sleep(Duration::from_millis(200));
    assert!(server.asked().is_empty());
}

#[test]
fn a_request_ends_with_its_time() {
    let server = Server::new(Answer::Hang);
    let patience = Duration::from_millis(300);
    let key = Key::parse(KEY).unwrap();
    let start = Instant::now();
    let sent = send(
        api(Service::Anthropic),
        &server.url,
        &key,
        Some(Vec::new()),
        patience,
        || true,
        || false,
    );
    let problem = sent.err().unwrap();
    assert_eq!(problem, Problem::Connection(Failure::TimedOut));
    assert!(start.elapsed() >= patience && start.elapsed() < 3 * patience);
    server.closed.recv_timeout(LIMIT).unwrap();
}

/// The user copied the key that RYM has, or one of any service.
#[test]
fn a_key_on_the_clipboard_is_not_sent_as_text() {
    for service in Service::ALL {
        for copied in [
            "test-1",
            KEY,
            "my key: sk-proj-1",
            "sk-svcacct-1",
            "AIzaSy1",
            "AQ.Ab81",
        ] {
            let server = Server::new(Answer::text(service, "WRITTEN"));
            let settings = settings(id(service), "off", "remote");
            let key = |_: &Mutex<Current>| Key::parse("test-1");
            let desk = Desk::copied(copied, &server.url, settings, |_| {}, key);
            let (pasted, problem) = desk.dictate();
            assert!(pasted.is_empty());
            assert!(problem.unwrap().contains("sent nothing"));
            assert!(server.asked().is_empty());
        }
    }
}

#[test]
fn the_check_of_a_key_sends_only_the_key() {
    let key = Key::parse(KEY).unwrap();
    let bearer = format!("Bearer {KEY}");
    for (service, path, name, value) in [
        (
            Service::Anthropic,
            "/v1/models/claude-haiku-5-5",
            "authorization",
            &*bearer,
        ),
        (
            Service::OpenAi,
            "/v1/models/gpt-6-luna",
            "authorization",
            &*bearer,
        ),
        (
            Service::Google,
            "/v1beta/models/gemini-3.5-flash-lite",
            "x-goog-api-key",
            KEY,
        ),
    ] {
        let check = |answer| {
            let server = Server::new(answer);
            let checked = check(api(service), &server.url, &key, || false);
            (checked, server.asked())
        };
        let (checked, asked) = check(Answer::Reply(200, "{}".into()));
        assert_eq!(checked, Ok(()));
        let [(head, body)] = &asked[..] else {
            panic!("{} requests", asked.len());
        };
        assert!(
            head.starts_with(&format!("GET {path} HTTP/1.1\r\n")),
            "{head}"
        );
        assert_eq!(header(head, name), Some(value));
        assert_eq!(head.matches(KEY).count(), 1);
        assert!(body.is_empty());

        let (checked, _) = check(Answer::error(401, json!({})));
        assert_eq!(checked, Err(Problem::WrongKey));
        if service == Service::Google {
            let (checked, _) = check(Answer::error(400, wrong_google_key()));
            assert_eq!(checked, Err(Problem::WrongKey));
        }
    }
}

#[test]
fn only_a_server_on_this_mac_can_stand_in_and_it_gets_another_key() {
    let mut items = Vec::new();
    for (service, url) in [
        (Service::Anthropic, "https://api.anthropic.com"),
        (Service::OpenAi, "https://api.openai.com"),
        (Service::Google, "https://generativelanguage.googleapis.com"),
    ] {
        let real = Endpoint::new(service, None).unwrap();
        assert_eq!(real.url, url);
        let test = Endpoint::new(service, Some("http://127.0.0.1:8080")).unwrap();
        assert_eq!(test.url, "http://127.0.0.1:8080");
        for (owner, start) in KEYS {
            let mine = Key::parse(&format!("{start}1")).unwrap();
            assert_eq!(real.takes(&mine), owner == service, "{start}");
            assert!(!test.takes(&mine));
        }
        assert!(real.takes(&Key::parse("sk-old").unwrap()));
        assert!(test.takes(&Key::parse("test-1").unwrap()));
        items.extend([real.item, test.item]);
    }
    let of = |name: &str| format!("io.github.odumpling.rym.{name}");
    let names = ["anthropic", "openai", "google"];
    let expected = names.map(|name| [of(name), of(&format!("{name}-test"))]);
    assert_eq!(items, expected.concat());

    for url in [
        "",
        "https://example.com",
        "http://127.0.0.1",
        "http://127.0.0.1:80@example.com",
        "http://127.0.0.1:80/",
        "http://127.0.0.1.example.com:80",
        "http://localhost:80",
    ] {
        assert!(
            Endpoint::new(Service::Anthropic, Some(url)).is_err(),
            "{url}"
        );
    }
}
