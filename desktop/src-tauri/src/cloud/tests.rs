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
use serde_json::Value;

use super::*;
use crate::formatting;
use crate::modes::Current;

const LIMIT: Duration = Duration::from_secs(5);
const KEY: &str = "sk-ant-KEY-MARKER";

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
    fn text(text: &str) -> Self {
        let thinking = json!({"type": "thinking", "thinking": "", "signature": "x"});
        let content = json!([thinking, {"type": "text", "text": text}]);
        let body = json!({"type": "message", "content": content, "stop_reason": "end_turn"});
        Self::Reply(200, body.to_string())
    }

    /// Like the service, which can repeat what it got.
    fn error(status: u16) -> Self {
        let message = "SPOKEN SELECTED COPIED INSTRUCTIONS sk-ant-KEY-MARKER";
        let error = json!({"type": "error", "error": {"type": "some_error", "message": message}});
        Self::Reply(status, error.to_string())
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
        let cloud = move |mode: CustomMode| {
            let (url, key) = (url.clone(), key.clone());
            let (keys, sending) = (chosen.clone(), chosen.clone());
            provider_with(
                mode,
                move || Ok((url, key(&keys).context("There is no key.")?)),
                move |mode, context| {
                    let settings = sending.lock().unwrap();
                    settings.may_send(mode, context)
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

#[test]
fn a_request_has_only_what_the_mode_may_send() {
    let sources = [
        ("off", "off"),
        ("local", "local"),
        ("remote", "local"),
        ("off", "remote"),
        ("remote", "remote"),
    ];
    for (selected_text, clipboard) in sources {
        let server = Server::new(Answer::text(" WRITTEN\n"));
        let desk = Desk::simple(&server.url, settings("cloud", selected_text, clipboard));
        let read = desk.sources.clone();
        assert_eq!(desk.dictate(), (vec!["WRITTEN".into()], None));

        let asked = server.asked();
        let [(head, body)] = &asked[..] else {
            panic!("{} requests", asked.len());
        };
        assert!(head.starts_with("POST /v1/messages HTTP/1.1\r\n"));
        let mut names: Vec<_> = head
            .lines()
            .filter_map(|line| line.split_once(": "))
            .map(|(name, _)| name.to_lowercase())
            .collect();
        names.sort();
        // macOS adds these by itself.
        names.retain(|name| !["accept-encoding", "connection"].contains(&name.as_str()));
        let expected = [
            "accept",
            "accept-language",
            "anthropic-version",
            "authorization",
            "content-length",
            "content-type",
            "host",
            "user-agent",
        ];
        assert_eq!(names, expected);
        assert_eq!(
            header(head, "authorization"),
            Some(&*format!("Bearer {KEY}"))
        );
        assert_eq!(header(head, "anthropic-version"), Some(VERSION));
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
        let body: Value = serde_json::from_str(body).unwrap();
        let context = Sources {
            selected_text: (selected_text == "remote").then(|| Excerpt::new("SELECTED".into())),
            clipboard: (clipboard == "remote").then(|| Excerpt::new("COPIED".into())),
        };
        let Mode::Custom(mode) = settings("cloud", "off", "off").default_mode() else {
            panic!("no mode");
        };
        let prompt = Prompt::new(&mode, "SPOKEN", &context);
        let (example, answer) = &prompt.examples[0];
        assert!(example.contains("EXAMPLE-IN") && answer == "EXAMPLE-OUT");
        let expected = json!({
            "model": "claude-haiku-5-5",
            "max_tokens": 16000,
            "output_config": {"effort": "low"},
            "system": prompt.task,
            "messages": [
                {"role": "user", "content": example},
                {"role": "assistant", "content": answer},
                {"role": "user", "content": prompt.request},
            ],
        });
        assert_eq!(body, expected);
    }
}

#[test]
fn plain_and_no_model_and_a_local_one_that_fails_send_nothing() {
    let server = Server::new(Answer::text("WRITTEN"));
    let mut plain = settings("cloud", "remote", "remote");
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
    let all = || settings("cloud", "remote", "remote");
    let deleted = |settings: &mut Current| settings.custom.clear();
    let off = |settings: &mut Current| settings.custom[0].model = ModelChoice::Off;
    let local = |settings: &mut Current| settings.custom[0].model = ModelChoice::Local;
    for change in [deleted, off, local] {
        for late in [false, true] {
            let server = Server::new(Answer::text("WRITTEN"));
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
    let server = Server::new(Answer::text("WRITTEN"));
    let desk = Desk::new(&server.url, all(), not_the_clipboard, |_| Key::parse(KEY));
    assert_eq!(desk.dictate(), (vec!["WRITTEN".into()], None));
    let asked = server.asked();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].1.contains("SELECTED") && !asked[0].1.contains("COPIED"));

    let server = Server::new(Answer::text("WRITTEN"));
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

#[test]
fn a_mode_that_gets_the_service_during_a_take_sends_nothing_yet() {
    let server = Server::new(Answer::text("WRITTEN"));
    let desk = Desk::new(
        &server.url,
        settings("off", "local", "local"),
        |now| *now.lock().unwrap() = settings("cloud", "remote", "remote"),
        |_| Key::parse(KEY),
    );
    assert_eq!(desk.dictate(), (vec!["SPOKEN".into()], None));
    assert!(server.asked().is_empty());
}

#[test]
fn without_a_key_there_is_no_request() {
    let server = Server::new(Answer::text("WRITTEN"));
    let desk = Desk::new(
        &server.url,
        settings("cloud", "off", "off"),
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

/// Every failure is one request, pastes nothing and quotes nothing.
#[test]
fn a_failure_is_not_repeated_and_not_quoted() {
    let spend = json!({"error": {"details": {"error_code": "enforced_spend_limit_reached"}}});
    let stopped = |reason: &str| {
        let content = json!([{"type": "text", "text": "HALF"}]);
        let body = json!({"content": content, "stop_reason": reason});
        Answer::Reply(200, body.to_string())
    };
    let elsewhere = Server::new(Answer::text("ELSEWHERE"));
    let failures = [
        (Answer::error(400), "refused the request"),
        (Answer::error(401), "does not accept your API key"),
        (Answer::error(402), "payment"),
        (Answer::error(403), "permission"),
        (
            Answer::error(404),
            "does not have access to Claude Haiku 5.5",
        ),
        (Answer::error(413), "too long"),
        (Answer::error(429), "too many requests"),
        (Answer::Reply(429, spend.to_string()), "spend limit"),
        (Answer::error(500), "has a problem"),
        (Answer::error(529), "has a problem"),
        (
            Answer::Redirect(elsewhere.url.clone()),
            "does not understand",
        ),
        (Answer::Reply(200, "SPOKEN {".into()), "does not understand"),
        (Answer::Close, "connection to Anthropic broke"),
        (stopped("refusal"), "declined"),
        (stopped("max_tokens"), "too long"),
        (stopped("pause_turn"), "does not understand"),
        (Answer::text(" \n"), "returned no text"),
    ];
    for (answer, expected) in failures {
        let server = Server::new(answer);
        let desk = Desk::simple(&server.url, settings("cloud", "remote", "remote"));
        let (pasted, problem) = desk.dictate();
        let problem = problem.expect(expected);
        assert!(problem.contains(expected), "{problem}");
        for marker in [
            "SPOKEN",
            "SELECTED",
            "COPIED",
            "INSTRUCTIONS",
            "MARKER",
            "HALF",
        ] {
            assert!(!problem.contains(marker), "{problem}");
        }
        assert!(pasted.is_empty());
        assert_eq!(server.asked().len(), 1, "{expected}");
    }
    assert!(elsewhere.asked().is_empty());

    let gone = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", gone.local_addr().unwrap());
    drop(gone);
    let desk = Desk::simple(&url, settings("cloud", "off", "off"));
    assert!(desk.dictate().1.unwrap().contains("cannot reach"));
}

#[test]
fn escape_ends_the_request_at_once_or_before_it_is_sent() {
    let server = Server::new(Answer::Hang);
    let desk = Desk::simple(&server.url, settings("cloud", "off", "off"));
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
    let server = Server::new(Answer::text("WRITTEN"));
    let ((reading, reads), (go, goes)) = (channel(), channel());
    let goes = Mutex::new(goes);
    let (returned, returns) = channel();
    let desk = Desk::new(
        &server.url,
        settings("cloud", "off", "off"),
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

/// The user copied the key that RYM has, or another one.
#[test]
fn a_key_on_the_clipboard_is_not_sent_as_text() {
    for (key, copied) in [("test-1", "test-1"), ("test-1", KEY)] {
        let server = Server::new(Answer::text("WRITTEN"));
        let settings = settings("cloud", "off", "remote");
        let desk = Desk::copied(copied, &server.url, settings, |_| {}, |_| Key::parse(key));
        let (pasted, problem) = desk.dictate();
        assert!(pasted.is_empty());
        assert!(problem.unwrap().contains("sent nothing"));
        assert!(server.asked().is_empty());
    }
}

#[test]
fn the_check_of_a_key_sends_only_the_key() {
    let key = Key::parse(KEY).unwrap();
    let server = Server::new(Answer::Reply(200, "{}".into()));
    assert_eq!(check(&server.url, &key, || false), Ok(()));
    let asked = server.asked();
    assert_eq!(asked.len(), 1);
    let (head, body) = &asked[0];
    assert!(head.starts_with("GET /v1/models/claude-haiku-5-5 HTTP/1.1\r\n"));
    assert_eq!(
        header(head, "authorization"),
        Some(&*format!("Bearer {KEY}"))
    );
    assert!(body.is_empty());

    let server = Server::new(Answer::error(401));
    assert_eq!(check(&server.url, &key, || false), Err(Problem::WrongKey));
}

#[test]
fn only_a_server_on_this_mac_can_stand_in_and_it_gets_another_key() {
    let real = Service::new(None).unwrap();
    assert_eq!(real.url, "https://api.anthropic.com");
    let test = Service::new(Some("http://127.0.0.1:8080")).unwrap();
    assert_eq!(test.url, "http://127.0.0.1:8080");
    assert_ne!(test.item, real.item);
    let mine = Key::parse(KEY).unwrap();
    assert!(real.takes(&mine) && !test.takes(&mine));
    assert!(test.takes(&Key::parse("test-1").unwrap()));
    for url in [
        "",
        "https://example.com",
        "http://127.0.0.1",
        "http://127.0.0.1:80@example.com",
        "http://127.0.0.1:80/",
        "http://127.0.0.1.example.com:80",
        "http://localhost:80",
    ] {
        assert!(Service::new(Some(url)).is_err(), "{url}");
    }
}
