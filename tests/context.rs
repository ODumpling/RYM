//! What a mode may read besides the voice, with a counting fake in place of macOS.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rym::audio::Clip;
use rym::context::{
    Access, Context, Excerpt, Found, LIMIT, Outcome, Place, Source, Sources, Unavailable,
};
use rym::engine::{Engine, Event, TakeId};
use rym::format::{Formatter, Provider, Request};
use rym::mode::{CustomMode, Mode, ModelChoice, Service};
use rym::paste::{Delivery, Skipped};

const PATIENCE: Duration = Duration::from_secs(5);

/// The texts of one size, which only the test about memory uses.
const COUNTED: usize = 3989;
static ALIVE: AtomicUsize = AtomicUsize::new(0);

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.size() == COUNTED {
            ALIVE.fetch_add(1, Relaxed);
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, memory: *mut u8, layout: Layout) {
        if layout.size() == COUNTED {
            ALIVE.fetch_sub(1, Relaxed);
        }
        unsafe { System.dealloc(memory, layout) }
    }
}

#[global_allocator]
static MEMORY: Counting = Counting;

fn access(selected_text: Access, clipboard: Access) -> Sources<Access> {
    Sources {
        selected_text,
        clipboard,
    }
}

fn found(text: &str) -> Found {
    Excerpt::new(text.into())
}

/// An engine whose mode has this access. It hears "said github", which its vocabulary corrects, and
/// pastes what the provider returns.
struct Desk {
    engine: Engine,
    events: Receiver<Event>,
    pasted: Receiver<String>,
    /// What the mode may do at this moment. A plain mode is `None`.
    access: Arc<Mutex<Option<Sources<Access>>>>,
}

impl Desk {
    fn new(
        place: Place,
        read: impl Fn(Source) -> Found + Send + Sync + 'static,
        format: impl Fn(&Request) -> String + Send + Sync + 'static,
    ) -> Self {
        let access = Arc::new(Mutex::new(None));
        let (active, now) = (access.clone(), access.clone());
        let format = Arc::new(format);
        let formatter = Formatter {
            mode: Box::new(move || match *active.lock().unwrap() {
                None => Mode::Plain,
                Some(context) => Mode::Custom(CustomMode {
                    id: "1".into(),
                    name: "Edit".into(),
                    prompt: String::new(),
                    examples: Vec::new(),
                    context,
                    model: ModelChoice::Off,
                }),
            }),
            provider: Box::new(move |_| {
                let format = format.clone();
                Some(Provider::new(place, move |request| Ok(format(request))))
            }),
            correct: Box::new(|text| text.replace("github", "GitHub")),
            context: Arc::new(read),
            consent: Box::new(move |_| now.lock().unwrap().unwrap_or_default()),
        };
        let clip = Clip::from_interleaved(&[0.0], 1, Clip::RATE).unwrap();
        let (paste, pasted) = channel();
        let aim = move || {
            let paste = paste.clone();
            move |text: &str| {
                paste.send(text.to_owned())?;
                Ok(Delivery::Confirmed)
            }
        };
        let transcribe = |_: &Clip| Ok("said github".to_owned());
        let (engine, events) = Engine::with_formatter(Box::new(clip), formatter, transcribe, aim);
        Self {
            engine,
            events,
            pasted,
            access,
        }
    }

    fn start(&self, access: Option<Sources<Access>>) {
        *self.access.lock().unwrap() = access;
        self.engine.start();
    }

    /// Returns the first event that passes, and drops those before it.
    #[track_caller]
    fn wait(&self, wanted: impl Fn(&Event) -> bool) -> Event {
        loop {
            let event = self.events.recv_timeout(PATIENCE).unwrap();
            if wanted(&event) {
                return event;
            }
        }
    }

    #[track_caller]
    fn dictate(&self, access: Option<Sources<Access>>) -> Delivery {
        self.start(access);
        self.engine.stop();
        match self.wait(|event| matches!(event, Event::Delivered { .. })) {
            Event::Delivered { delivery, .. } => delivery,
            _ => unreachable!(),
        }
    }
}

/// The texts that a provider got.
fn texts(context: &Context) -> [Option<&str>; 2] {
    [&context.selected_text, &context.clipboard]
        .map(|found| Some(found.as_ref()?.as_ref().ok()?.text()))
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_source_that_is_off_is_never_asked_for() {
    let asked = Arc::new([AtomicUsize::new(0), AtomicUsize::new(0)]);
    let count = asked.clone();
    let read = move |source| {
        count[source as usize].fetch_add(1, Relaxed);
        found("context")
    };
    let desk = Desk::new(Place::Local, read, |_| "written".into());
    use Access::{Local, Off, Remote};
    for (access, expected) in [
        (None, [0, 0]),
        (Some(access(Off, Off)), [0, 0]),
        (Some(access(Local, Off)), [1, 0]),
        (Some(access(Off, Local)), [1, 1]),
        (Some(access(Remote, Local)), [2, 2]),
    ] {
        assert_eq!(desk.dictate(access), Delivery::Confirmed);
        let asked = [asked[0].load(Relaxed), asked[1].load(Relaxed)];
        assert_eq!(asked, expected, "{access:?}");
    }
}

#[test]
fn a_remote_provider_gets_only_what_the_user_let_it_have() {
    use Access::{Local, Off, Remote};
    let selected = Some("selected");
    let copied = Some("copied");
    for (place, access, expected) in [
        (
            Place::Remote(Service::Anthropic),
            access(Local, Local),
            [None, None],
        ),
        (
            Place::Remote(Service::Anthropic),
            access(Remote, Local),
            [selected, None],
        ),
        (
            Place::Remote(Service::Anthropic),
            access(Off, Remote),
            [None, copied],
        ),
        (Place::Local, access(Local, Remote), [selected, copied]),
    ] {
        let read = |source| match source {
            Source::SelectedText => found("selected"),
            Source::Clipboard => found("copied"),
        };
        let desk = Desk::new(place, read, move |request| {
            assert_eq!(texts(&request.context), expected, "{place:?} {access:?}");
            // Not even that there was something.
            let left_out = expected[0].is_none() && place == Place::Remote(Service::Anthropic);
            assert!(!left_out || request.context.selected_text.is_none());
            "written".into()
        });
        assert_eq!(desk.dictate(Some(access)), Delivery::Confirmed);
    }
}

#[test]
fn the_vocabulary_changes_only_the_transcript() {
    let read = |source| match source {
        Source::SelectedText => found("selected github"),
        Source::Clipboard => found("copied github"),
    };
    let desk = Desk::new(Place::Local, read, |request| {
        let expected = [Some("selected github"), Some("copied github")];
        assert_eq!(texts(&request.context), expected);
        request.transcript.to_owned()
    });
    let both = access(Access::Local, Access::Local);
    assert_eq!(desk.dictate(Some(both)), Delivery::Confirmed);
    assert_eq!(desk.pasted.recv().unwrap(), "said GitHub");
}

#[test]
fn consent_can_be_taken_back_but_not_given_during_a_take() {
    use Access::{Local, Off, Remote};
    for (place, start, then, expected) in [
        (
            Place::Remote(Service::Anthropic),
            access(Remote, Remote),
            access(Local, Remote),
            [None, Some("text")],
        ),
        (
            Place::Remote(Service::Anthropic),
            access(Remote, Remote),
            access(Off, Off),
            [None, None],
        ),
        (
            Place::Remote(Service::Anthropic),
            access(Local, Off),
            access(Remote, Remote),
            [None, None],
        ),
        // It stays on this Mac, so the take keeps what it started with.
        (
            Place::Local,
            access(Local, Off),
            access(Off, Local),
            [Some("text"), None],
        ),
    ] {
        let desk = Desk::new(
            place,
            |_| found("text"),
            |request| format!("{:?}", texts(&request.context)),
        );
        desk.start(Some(start));
        desk.wait(|event| matches!(event, Event::Context { .. }));
        *desk.access.lock().unwrap() = Some(then);
        desk.engine.stop();
        let pasted = desk.pasted.recv_timeout(PATIENCE).unwrap();
        assert_eq!(pasted, format!("{expected:?}"), "{start:?} {then:?}");
    }
}

#[test]
fn a_later_take_never_gets_the_context_of_an_earlier_one() {
    let takes = AtomicUsize::new(0);
    let read = move |_| found(&format!("context {}", takes.fetch_add(1, Relaxed) + 1));
    let desk = Desk::new(Place::Local, read, |request| {
        format!("{:?}", texts(&request.context))
    });
    let selection = Some(access(Access::Local, Access::Off));
    let clipboard = Some(access(Access::Off, Access::Local));
    let off = Some(access(Access::Off, Access::Off));
    desk.dictate(selection);
    desk.dictate(off);
    // This one reads, but is cancelled.
    desk.start(selection);
    desk.wait(|event| matches!(event, Event::Context { .. }));
    desk.engine.cancel();
    desk.dictate(clipboard);
    let expected = [
        r#"[Some("context 1"), None]"#,
        "[None, None]",
        r#"[None, Some("context 3")]"#,
    ];
    for expected in expected {
        assert_eq!(desk.pasted.recv_timeout(PATIENCE).unwrap(), expected);
    }
}

#[test]
fn a_cancelled_take_frees_its_context() {
    let (reading, reads) = channel();
    let (go_on, wait) = channel::<()>();
    let wait = Mutex::new(wait);
    let read = move |_| {
        let text = found(&"x".repeat(COUNTED));
        reading.send(()).unwrap();
        wait.lock().unwrap().recv().unwrap();
        text
    };
    let desk = Desk::new(Place::Local, read, |request| {
        while !request.is_cancelled() {
            thread::sleep(Duration::from_millis(5));
        }
        "late".into()
    });
    let alive = || ALIVE.load(Relaxed);
    let both = Some(access(Access::Local, Access::Local));
    let start = || {
        desk.start(both);
        for _ in 0..2 {
            reads.recv_timeout(PATIENCE).unwrap();
        }
        assert_eq!(alive(), 2);
    };
    let answer = || (0..2).for_each(|_| go_on.send(()).unwrap());

    // While the sources are read.
    start();
    desk.engine.cancel();
    desk.wait(|event| matches!(event, Event::Cancelled { .. }));
    answer();
    wait_until("both texts are freed", || alive() == 0);

    // After that.
    start();
    answer();
    for _ in 0..2 {
        desk.wait(|event| matches!(event, Event::Context { .. }));
    }
    desk.engine.cancel();
    wait_until("both texts are freed", || alive() == 0);

    // During the formatting, once the provider stops.
    start();
    answer();
    desk.engine.stop();
    desk.wait(|event| matches!(event, Event::Formatting { .. }));
    assert_eq!(alive(), 2);
    desk.engine.cancel();
    wait_until("the provider's texts are freed", || alive() == 0);
    drop(desk.engine);
    assert_eq!(desk.pasted.iter().count(), 0);
}

#[test]
fn a_cancel_while_a_source_is_read_keeps_the_text_from_the_provider() {
    let (hang, hanging) = channel::<()>();
    let hanging = Mutex::new(hanging);
    let read = move |_| {
        let _ = hanging.lock().unwrap().recv();
        found("late")
    };
    let runs = Arc::new(AtomicUsize::new(0));
    let count = runs.clone();
    let desk = Desk::new(Place::Remote(Service::Anthropic), read, move |_| {
        count.fetch_add(1, Relaxed);
        "written".into()
    });
    desk.start(Some(access(Access::Remote, Access::Off)));
    desk.engine.stop();
    desk.wait(|event| matches!(event, Event::Transcribed { .. }));
    // Now it waits for the source.
    thread::sleep(Duration::from_millis(100));
    desk.engine.cancel();
    desk.wait(|event| matches!(event, Event::Cancelled { .. }));
    drop(hang);
    thread::sleep(Duration::from_millis(100));
    assert_eq!(runs.load(Relaxed), 0);
}

#[test]
fn a_source_that_does_not_answer_delays_neither_the_recording_nor_the_text_for_long() {
    let (hang, hanging) = channel::<()>();
    let hanging = Mutex::new(hanging);
    let read = move |source| {
        if source == Source::Clipboard {
            let _ = hanging.lock().unwrap().recv();
        }
        found("text")
    };
    let desk = Desk::new(Place::Local, read, |request| {
        assert_eq!(texts(&request.context), [Some("text"), None]);
        "written".into()
    });
    desk.start(Some(access(Access::Local, Access::Local)));
    desk.wait(|event| matches!(event, Event::Recording { .. }));
    desk.engine.stop();
    let stopped = Instant::now();
    let event = desk.wait(|event| matches!(event, Event::Formatting { .. }));
    let Event::Formatting { context, .. } = event else {
        unreachable!()
    };
    assert!(stopped.elapsed() < Duration::from_secs(2));
    let no_answer = Outcome::Unavailable(Unavailable::NoAnswer);
    assert_eq!(context.selected_text, Some(Outcome::Whole));
    assert_eq!(context.clipboard, Some(no_answer));
    assert_eq!(desk.pasted.recv_timeout(PATIENCE).unwrap(), "written");
    drop(hang);
}

#[test]
fn a_text_about_a_part_of_the_selection_does_not_replace_all_of_it() {
    let long = |_| found(&"x".repeat(LIMIT + 1));
    let desk = Desk::new(Place::Local, long, |_| "shorter".into());
    let skipped = Delivery::Skipped(Skipped::SelectionTruncated);
    let selection = access(Access::Local, Access::Off);
    assert_eq!(desk.dictate(Some(selection)), skipped);
    // A long clipboard is only something to read.
    let clipboard = access(Access::Off, Access::Local);
    assert_eq!(desk.dictate(Some(clipboard)), Delivery::Confirmed);

    // The provider knows nothing of the selection, so its text is about the voice.
    let desk = Desk::new(Place::Remote(Service::Anthropic), long, |_| {
        "written".into()
    });
    assert_eq!(desk.dictate(Some(selection)), Delivery::Confirmed);
}

#[test]
fn no_event_quotes_the_context() {
    let desk = Desk::new(Place::Local, |_| found("marker"), |_| "written".into());
    desk.start(Some(access(Access::Local, Access::Local)));
    let shown = desk.wait(|event| matches!(event, Event::Context { .. }));
    assert!(matches!(
        shown,
        Event::Context {
            take: TakeId(1),
            outcome: Outcome::Whole,
            ..
        }
    ));
    desk.engine.stop();
    drop(desk.engine);
    let mut lines = vec![format!("{shown} {shown:?}")];
    lines.extend(desk.events.iter().map(|event| format!("{event} {event:?}")));
    assert!(
        lines.iter().all(|line| !line.contains("marker")),
        "{lines:?}"
    );
}
