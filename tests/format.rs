//! Takes in a custom mode, with fake providers.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow};
use rym::audio::Clip;
use rym::context::{Excerpt, Place, Sources};
use rym::engine::{Engine, Event};
use rym::format::{Formatter, Provider, Request, TIMEOUT};
use rym::mode::{Clean, CustomMode, Mode, ModelChoice};
use rym::paste::Delivery;

const LIMIT: Duration = Duration::from_secs(5);

fn custom(name: &str) -> Mode {
    Mode::Custom(CustomMode {
        id: name.into(),
        name: name.into(),
        prompt: format!("prompt of {name}"),
        examples: Vec::new(),
        context: Sources::default(),
        model: ModelChoice::Off,
    })
}

fn named(mode: &Mode) -> &CustomMode {
    match mode {
        Mode::Custom(mode) => mode,
        other => panic!("{other:?}"),
    }
}

/// An engine that hears `text 1` in the first take, `text 2` in the second and so on.
struct Desk {
    engine: Engine,
    events: Receiver<Event>,
    pasted: Receiver<String>,
    mode: Arc<Mutex<Mode>>,
}

impl Desk {
    fn new(provider: impl Fn(&Mode) -> Option<Provider> + Send + 'static) -> Self {
        let mode = Arc::new(Mutex::new(custom("email")));
        let active = mode.clone();
        let formatter = Formatter {
            mode: Box::new(move || active.lock().unwrap().clone()),
            provider: Box::new(provider),
            context: Arc::new(|_| panic!("no mode here uses a source")),
            consent: Box::new(|_| Sources::default()),
            ..Default::default()
        };
        let clip = Clip::from_interleaved(&[0.0], 1, Clip::RATE).unwrap();
        let mut take = 0;
        let transcribe = move |_: &Clip| {
            take += 1;
            Ok(format!("text {take}"))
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
            mode,
        }
    }

    fn dictate(&self) {
        self.engine.start();
        self.engine.stop();
    }

    #[track_caller]
    fn expect(&self, expected: &[&str]) {
        for expected in expected {
            let event = self.events.recv_timeout(LIMIT).expect(expected);
            assert_eq!(describe(event), *expected);
        }
    }

    /// Shuts down and returns every text that was pasted.
    #[track_caller]
    fn end(self) -> Vec<String> {
        drop(self.engine);
        assert_eq!(self.events.iter().map(describe).count(), 0);
        self.pasted.iter().collect()
    }
}

fn describe(event: Event) -> String {
    match event {
        Event::Recording { take, .. } => format!("{} recording", take.0),
        Event::Transcribing { take, .. } => format!("{} transcribing", take.0),
        Event::Transcribed { take, text, .. } => format!("{} said {text}", take.0),
        Event::Formatting { take, .. } => format!("{} formatting", take.0),
        Event::Formatted { take, text, .. } => format!("{} formatted {text}", take.0),
        Event::Cancelled { take } => format!("{} cancelled", take.0),
        Event::NoSpeech { take } => format!("{} no speech", take.0),
        Event::Delivered { take, .. } => format!("{} delivered", take.0),
        Event::Failed { take, stage, error } => format!("{} {stage:?}: {error:#}", take.0),
        other => panic!("{other:?}"),
    }
}

/// A request that waits for the test. It goes on after a cancel, like a provider that hangs.
struct Asked {
    transcript: String,
    answer: Sender<&'static str>,
    /// Whether the provider was told to stop before it had the answer.
    was_cancelled: Receiver<bool>,
}

fn slow(
    timeout: Duration,
) -> (
    impl Fn(&Mode) -> Option<Provider> + Send + 'static,
    Receiver<Asked>,
) {
    let (asked, requests) = channel();
    let provider = move |_: &Mode| {
        let asked = asked.clone();
        let format = move |request: &Request| {
            let (answer, answers) = channel();
            let (cancelled, was_cancelled) = channel();
            let sent = asked.send(Asked {
                transcript: request.transcript.clone(),
                answer,
                was_cancelled,
            });
            sent.expect("the test listens");
            let text = answers.recv()?;
            cancelled.send(request.is_cancelled())?;
            Ok(text.to_owned())
        };
        Some(Provider {
            timeout,
            ..Provider::new(Place::Local, format)
        })
    };
    (provider, requests)
}

const TAKE_1: [&str; 4] = [
    "1 recording",
    "1 transcribing",
    "1 said text 1",
    "1 formatting",
];
const TAKE_2: [&str; 4] = [
    "2 recording",
    "2 transcribing",
    "2 said text 2",
    "2 formatting",
];

#[test]
fn a_provider_gets_the_transcript_and_the_mode_of_the_take_and_its_text_is_pasted_once() {
    let desk = Desk::new(|mode| {
        let mode = named(mode).clone();
        Some(Provider::new(Place::Local, move |request| {
            assert!(!request.is_cancelled());
            assert!(request.time_left() > TIMEOUT / 2);
            let transcript = &request.transcript;
            Ok(format!(
                "\n{transcript} by {}, {}\n\n",
                mode.name, mode.prompt
            ))
        }))
    });
    desk.engine.start();
    desk.expect(&["1 recording"]);
    *desk.mode.lock().unwrap() = custom("notes");
    desk.engine.stop();
    desk.expect(&TAKE_1[1..]);
    let text = "text 1 by email, prompt of email";
    desk.expect(&[&format!("1 formatted {text}"), "1 delivered"]);
    assert_eq!(desk.end(), [text]);
}

#[test]
fn plain_takes_empty_transcripts_and_cancelled_takes_never_ask_for_a_provider() {
    let formatter = |mode| Formatter {
        mode: Box::new(move || custom_or_plain(mode)),
        provider: Box::new(|_| panic!("asked for a provider")),
        context: Arc::new(|_| panic!("no mode here uses a source")),
        consent: Box::new(|_| Sources::default()),
        ..Default::default()
    };
    let clip = || Box::new(Clip::from_interleaved(&[0.0], 1, Clip::RATE).unwrap());
    let aim = || |_: &str| Ok(Delivery::Confirmed);
    let said = |text: &'static str| move |_: &Clip| Ok(text.to_owned());

    let (engine, events) = Engine::with_formatter(clip(), formatter(""), said("text"), aim);
    engine.start();
    engine.stop();
    let plain: Vec<_> = events.iter().take(4).map(describe).collect();
    assert_eq!(plain[2..], ["1 said text", "1 delivered"]);

    let (engine, events) = Engine::with_formatter(clip(), formatter("email"), said(""), aim);
    engine.start();
    engine.cancel();
    engine.start();
    engine.stop();
    let last = events.iter().nth(4).unwrap();
    assert!(matches!(last, Event::NoSpeech { .. }), "{last:?}");
}

#[test]
fn a_correction_applies_to_every_mode_and_keeps_what_was_heard() {
    for (mode, pasted) in [("", "GitHub"), ("email", "Dear GitHub")] {
        let formatter = Formatter {
            mode: Box::new(move || custom_or_plain(mode)),
            correct: Box::new(|text| text.replace("github", "GitHub")),
            provider: Box::new(|_| {
                Some(Provider::new(Place::Local, |request| {
                    Ok(format!("Dear {}", request.transcript))
                }))
            }),
            ..Default::default()
        };
        assert_eq!(
            dictate(formatter),
            ("github".into(), "GitHub".into(), pasted.into())
        );
    }
    let broken = Formatter {
        correct: Box::new(|text| panic!("cannot correct {text}")),
        ..Default::default()
    };
    let heard = "github".to_owned();
    assert_eq!(dictate(broken), (heard.clone(), heard.clone(), heard));
}

/// What was heard, the transcript and what was pasted, for one take that hears "github".
fn dictate(formatter: Formatter) -> (String, String, String) {
    let clip = Clip::from_interleaved(&[0.0], 1, Clip::RATE).unwrap();
    let (paste, pasted) = channel();
    let aim = move || {
        let paste = paste.clone();
        move |text: &str| {
            paste.send(text.to_owned())?;
            Ok(Delivery::Confirmed)
        }
    };
    let transcribe = |_: &Clip| Ok("github".to_owned());
    let (engine, events) = Engine::with_formatter(Box::new(clip), formatter, transcribe, aim);
    engine.start();
    engine.stop();
    let transcribed = events.iter().find_map(|event| match event {
        Event::Transcribed { heard, text, .. } => Some((heard, text)),
        _ => None,
    });
    let (heard, text) = transcribed.unwrap();
    (heard, text, pasted.recv_timeout(LIMIT).unwrap())
}

fn custom_or_plain(name: &str) -> Mode {
    match name {
        "" => Mode::Plain,
        name => custom(name),
    }
}

#[test]
fn without_a_provider_the_transcript_is_pasted() {
    let desk = Desk::new(|_| None);
    desk.dictate();
    desk.expect(&TAKE_1[..3]);
    desk.expect(&["1 delivered"]);
    assert_eq!(desk.end(), ["text 1"]);
}

#[test]
fn a_failed_provider_pastes_nothing_and_the_next_take_works() {
    let desk = Desk::new(|mode| {
        let name = named(mode).name.clone();
        assert_ne!(name, "no choice");
        Some(Provider::new(Place::Local, move |request| {
            match name.as_str() {
                "unavailable" => Err(anyhow!("cannot send {}", request.transcript))
                    .context("The model is missing."),
                "blank" => Ok(" \n".into()),
                "panics" => panic!("cannot format {}", request.transcript),
                name => Ok(name.into()),
            }
        }))
    });
    for (take, (mode, outcome)) in [
        ("unavailable", "Formatting: The model is missing."),
        ("blank", "Formatting: The language model returned no text."),
        // A cause and the message of a panic can quote the text.
        ("panics", "Formatting: The language model failed."),
        ("no choice", "Formatting: The language model failed."),
        ("works", "formatted works"),
    ]
    .into_iter()
    .enumerate()
    {
        let take = take + 1;
        *desk.mode.lock().unwrap() = custom(mode);
        desk.dictate();
        for step in ["recording", "transcribing", &format!("said text {take}")] {
            desk.expect(&[&format!("{take} {step}")]);
        }
        if mode != "no choice" {
            desk.expect(&[&format!("{take} formatting")]);
        }
        desk.expect(&[&format!("{take} {outcome}")]);
    }
    desk.expect(&["5 delivered"]);
    assert_eq!(desk.end(), ["works"]);
}

/// A custom mode whose provider returns nothing fails, see `a_failed_provider_pastes_nothing`.
#[test]
fn a_provider_that_may_leave_out_everything_ends_the_take_without_a_failure() {
    let desk = Desk::new(|mode| {
        assert_eq!(*mode, Mode::Clean(Clean::default()));
        let tidy = |request: &Request| {
            let only_filler = request.transcript == "text 1";
            Ok(if only_filler { " \n" } else { "Text." }.into())
        };
        Some(Provider {
            may_be_empty: true,
            ..Provider::new(Place::Local, tidy)
        })
    });
    *desk.mode.lock().unwrap() = Mode::Clean(Clean::default());
    desk.dictate();
    desk.expect(&TAKE_1);
    desk.expect(&["1 no speech"]);
    desk.dictate();
    desk.expect(&TAKE_2);
    desk.expect(&["2 formatted Text.", "2 delivered"]);
    assert_eq!(desk.end(), ["Text."]);
}

#[test]
fn clean_never_reads_the_selected_text_or_the_clipboard() {
    let reads = Arc::new(AtomicUsize::new(0));
    let count = reads.clone();
    let formatter = Formatter {
        mode: Box::new(|| Mode::Clean(Clean::default())),
        provider: Box::new(|_| {
            Some(Provider::new(Place::Local, |request| {
                Ok(format!(
                    "{}{}",
                    request.transcript,
                    request.context.quoted()
                ))
            }))
        }),
        context: Arc::new(move |_| {
            count.fetch_add(1, Ordering::Relaxed);
            Excerpt::new("other text".into())
        }),
        consent: Box::new(|_| panic!("asked for consent")),
        ..Default::default()
    };
    assert_eq!(dictate(formatter).2, "github");
    assert_eq!(reads.load(Ordering::Relaxed), 0);
}

#[test]
fn a_provider_that_hangs_is_given_up_and_its_late_text_goes_nowhere() {
    let (provider, requests) = slow(Duration::from_millis(100));
    let desk = Desk::new(provider);
    desk.dictate();
    desk.expect(&TAKE_1);
    let first = requests.recv_timeout(LIMIT).unwrap();
    desk.expect(&["1 Formatting: The language model took too long."]);

    // The first answer arrives while the second take waits for its own.
    desk.dictate();
    desk.expect(&TAKE_2);
    let second = requests.recv_timeout(LIMIT).unwrap();
    assert_eq!(
        [&*first.transcript, &*second.transcript],
        ["text 1", "text 2"]
    );
    first.answer.send("late").unwrap();
    assert_eq!(first.was_cancelled.recv_timeout(LIMIT), Ok(true));
    second.answer.send("in time").unwrap();
    desk.expect(&["2 formatted in time", "2 delivered"]);
    assert_eq!(desk.end(), ["in time"]);
}

#[test]
fn cancel_ends_the_formatting_and_a_late_text_goes_nowhere() {
    let (provider, requests) = slow(TIMEOUT);
    let desk = Desk::new(provider);
    desk.dictate();
    desk.expect(&TAKE_1);
    let first = requests.recv_timeout(LIMIT).unwrap();
    desk.engine.cancel();
    desk.expect(&["1 cancelled"]);
    desk.dictate();
    desk.expect(&TAKE_2);
    let second = requests.recv_timeout(LIMIT).unwrap();
    second.answer.send("second").unwrap();
    desk.expect(&["2 formatted second", "2 delivered"]);
    first.answer.send("late").unwrap();
    assert_eq!(first.was_cancelled.recv_timeout(LIMIT), Ok(true));
    // Nothing is left to cancel.
    desk.engine.cancel();
    assert_eq!(desk.end(), ["second"]);
}

#[test]
fn a_new_take_records_during_the_formatting_and_is_cancelled_first() {
    let (provider, requests) = slow(TIMEOUT);
    let desk = Desk::new(provider);
    desk.dictate();
    desk.expect(&TAKE_1);
    desk.engine.start();
    desk.expect(&["2 recording"]);
    desk.engine.cancel();
    desk.expect(&["2 cancelled"]);
    // Picking a shortcut discards only a recording.
    drop(desk.engine.pick_key());
    // The third take is ready first, but waits for its turn.
    desk.dictate();
    desk.expect(&["3 recording", "3 transcribing"]);
    let first = requests.recv_timeout(LIMIT).unwrap();
    first.answer.send("first").unwrap();
    assert_eq!(first.was_cancelled.recv_timeout(LIMIT), Ok(false));
    desk.expect(&["1 formatted first", "1 delivered"]);
    desk.expect(&["3 said text 2", "3 formatting"]);
    let third = requests.recv_timeout(LIMIT).unwrap();
    third.answer.send("third").unwrap();
    desk.expect(&["3 formatted third", "3 delivered"]);
    assert_eq!(desk.end(), ["first", "third"]);
}

#[test]
fn shutdown_does_not_wait_for_a_provider() {
    let (provider, requests) = slow(TIMEOUT);
    let desk = Desk::new(provider);
    desk.dictate();
    desk.dictate();
    desk.expect(&["1 recording", "1 transcribing"]);
    let first = requests.recv_timeout(LIMIT).unwrap();
    let started = Instant::now();
    desk.engine.shutdown();
    let rest: Vec<_> = desk.events.iter().map(describe).collect();
    assert!(started.elapsed() < LIMIT);
    assert_eq!(rest.last().unwrap(), "2 cancelled");
    assert!(rest.contains(&"1 cancelled".into()));
    first.answer.send("late").unwrap();
    assert_eq!(first.was_cancelled.recv_timeout(LIMIT), Ok(true));
    assert!(desk.end().is_empty());
}
