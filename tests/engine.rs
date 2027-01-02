use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use rym::audio::{Clip, Recording, Source};
use rym::engine::{Engine, Event, TakeId};
use rym::format::Formatter;
use rym::mode::{CustomMode, Mode, PickMode};
use rym::paste::Delivery;

/// A `Source` whose takes hold their own number as the only sample.
#[derive(Default)]
struct FakeInput {
    opened: usize,
    unplugged: Vec<usize>,
    cut_off: Vec<usize>,
    open_now: Arc<AtomicUsize>,
}

struct FakeRecording {
    number: usize,
    cut_off: bool,
    open_now: Arc<AtomicUsize>,
}

impl Source for FakeInput {
    fn open(&mut self) -> Result<Box<dyn Recording>> {
        self.opened += 1;
        if self.opened == 9 {
            panic!("bad driver");
        }
        if self.unplugged.contains(&self.opened) {
            bail!("unplugged");
        }
        self.open_now.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(FakeRecording {
            number: self.opened,
            cut_off: self.cut_off.contains(&self.opened),
            open_now: self.open_now.clone(),
        }))
    }
}

impl Recording for FakeRecording {
    fn finish(self: Box<Self>) -> Result<Clip> {
        if self.cut_off {
            bail!("cut off");
        }
        Clip::from_interleaved(&[self.number as f32], 1, Clip::RATE)
    }
}

impl Drop for FakeRecording {
    fn drop(&mut self) {
        self.open_now.fetch_sub(1, Ordering::SeqCst);
    }
}

fn number(clip: &Clip) -> usize {
    clip.samples()[0] as usize
}

type Deliver = Box<dyn FnOnce(&str) -> Result<Delivery> + Send>;

/// Reports each text an app would have received.
fn delivery() -> (
    impl Fn() -> Deliver + Send + Sync + 'static,
    Receiver<String>,
) {
    let (tx, rx) = channel();
    let aim = move || {
        let tx = tx.clone();
        Box::new(move |text: &str| {
            tx.send(text.to_owned())?;
            Ok(Delivery::Confirmed)
        }) as Deliver
    };
    (aim, rx)
}

/// A transcriber that waits for the test: it reports each take it begins, then waits for a go.
struct Gate {
    begun: Receiver<usize>,
    go: Sender<()>,
}

fn gated() -> (impl FnMut(&Clip) -> Result<String> + Send + 'static, Gate) {
    let (begun_tx, begun) = channel();
    let (go, go_rx) = channel();
    let transcribe = move |clip: &Clip| {
        begun_tx.send(number(clip))?;
        go_rx.recv()?;
        Ok(format!("text {}", number(clip)))
    };
    (transcribe, Gate { begun, go })
}

const LIMIT: Duration = Duration::from_secs(5);

fn describe(event: Event) -> String {
    match event {
        Event::Recording { take, .. } => format!("{} recording", take.0),
        Event::Transcribing { take, .. } => format!("{} transcribing", take.0),
        Event::Transcribed { take, text, .. } => format!("{} transcribed {text}", take.0),
        Event::Formatting { .. } | Event::Formatted { .. } => panic!("{event:?}"),
        Event::Cancelled { take } => format!("{} cancelled", take.0),
        Event::NoSpeech { take } => format!("{} no speech", take.0),
        Event::Delivered { take, .. } => format!("{} delivered", take.0),
        Event::Failed { take, stage, error } => format!("{} {stage:?} failed: {error}", take.0),
        Event::Paused => "paused".into(),
        Event::Resumed => "resumed".into(),
        Event::Context { .. } => panic!("no mode here uses a source"),
    }
}

#[track_caller]
fn expect(events: &Receiver<Event>, expected: &[&str]) {
    for expected in expected {
        let event = events.recv_timeout(LIMIT).expect(expected);
        assert_eq!(describe(event), *expected);
    }
}

#[track_caller]
fn expect_end(events: &Receiver<Event>) {
    use std::sync::mpsc::RecvTimeoutError::Disconnected;
    match events.recv_timeout(LIMIT) {
        Err(error) => assert_eq!(error, Disconnected),
        Ok(event) => panic!("unexpected event: {}", describe(event)),
    }
}

#[test]
fn a_take_records_while_the_previous_one_is_transcribed() {
    let (transcribe, gate) = gated();
    let (aim, delivered) = delivery();
    let (engine, events) = Engine::new(Box::new(FakeInput::default()), transcribe, aim);

    engine.start();
    engine.stop();
    assert_eq!(gate.begun.recv_timeout(LIMIT), Ok(1));
    engine.start();
    expect(&events, &["1 recording", "1 transcribing", "2 recording"]);

    gate.go.send(()).unwrap();
    expect(&events, &["1 transcribed text 1", "1 delivered"]);
    engine.stop();
    gate.go.send(()).unwrap();
    expect(
        &events,
        &["2 transcribing", "2 transcribed text 2", "2 delivered"],
    );
    drop(engine);
    expect_end(&events);
    assert_eq!(delivered.iter().collect::<Vec<_>>(), ["text 1", "text 2"]);
    assert!(TakeId(1) < TakeId(2));
}

#[test]
fn cancel_discards_only_the_current_recording() {
    let input = FakeInput::default();
    let open_now = input.open_now.clone();
    let (transcribe, gate) = gated();
    let (aim, delivered) = delivery();
    let (engine, events) = Engine::new(Box::new(input), transcribe, aim);

    engine.start();
    engine.stop();
    engine.start();
    expect(&events, &["1 recording", "1 transcribing", "2 recording"]);
    assert_eq!(open_now.load(Ordering::SeqCst), 1);
    engine.cancel();
    expect(&events, &["2 cancelled"]);
    assert_eq!(open_now.load(Ordering::SeqCst), 0);
    engine.stop();
    engine.start();
    engine.stop();
    expect(&events, &["3 recording", "3 transcribing"]);

    gate.go.send(()).unwrap();
    gate.go.send(()).unwrap();
    expect(&events, &["1 transcribed text 1", "1 delivered"]);
    expect(&events, &["3 transcribed text 3", "3 delivered"]);
    drop(engine);
    expect_end(&events);
    assert_eq!(gate.begun.iter().collect::<Vec<_>>(), [1, 3]);
    assert_eq!(delivered.iter().collect::<Vec<_>>(), ["text 1", "text 3"]);
}

#[test]
fn pause_releases_the_input_and_blocks_takes_until_resume() {
    let input = FakeInput::default();
    let open_now = input.open_now.clone();
    let (transcribe, gate) = gated();
    let (deliver, delivered) = delivery();
    let (engine, events) = Engine::new(Box::new(input), transcribe, deliver);

    engine.start();
    engine.stop();
    engine.start();
    expect(&events, &["1 recording", "1 transcribing", "2 recording"]);
    engine.pause();
    expect(&events, &["2 cancelled", "paused"]);
    assert_eq!(open_now.load(Ordering::SeqCst), 0);

    engine.start();
    engine.stop();
    engine.pause();
    gate.go.send(()).unwrap();
    expect(&events, &["1 transcribed text 1", "1 delivered"]);

    engine.resume();
    engine.resume();
    engine.start();
    engine.cancel();
    expect(&events, &["resumed", "3 recording", "3 cancelled"]);
    drop(engine);
    expect_end(&events);
    assert_eq!(delivered.iter().collect::<Vec<_>>(), ["text 1"]);
}

#[test]
fn a_failed_take_does_not_end_dictation() {
    let input = FakeInput {
        unplugged: vec![1],
        cut_off: vec![2],
        ..Default::default()
    };
    let transcribe = |clip: &Clip| match number(clip) {
        3 => bail!("out of memory"),
        4 => panic!("bad model state"),
        5 => Ok(String::new()),
        n => Ok(format!("text {n}")),
    };
    let aim = || {
        |text: &str| match text {
            "text 6" => bail!("no access"),
            "text 7" => panic!("bad clipboard"),
            _ => Ok(Delivery::Unconfirmed),
        }
    };
    let (engine, events) = Engine::new(Box::new(input), transcribe, aim);

    for outcome in [
        &["1 Capture failed: unplugged"][..],
        &["2 recording", "2 Capture failed: cut off"],
        &[
            "3 recording",
            "3 transcribing",
            "3 Transcription failed: out of memory",
        ],
        &[
            "4 recording",
            "4 transcribing",
            "4 Transcription failed: panicked: bad model state",
        ],
        &["5 recording", "5 transcribing", "5 no speech"],
        &[
            "6 recording",
            "6 transcribing",
            "6 transcribed text 6",
            "6 Delivery failed: no access",
        ],
        &[
            "7 recording",
            "7 transcribing",
            "7 transcribed text 7",
            "7 Delivery failed: panicked: bad clipboard",
        ],
        &[
            "8 recording",
            "8 transcribing",
            "8 transcribed text 8",
            "8 delivered",
        ],
        &["9 Capture failed: panicked: bad driver"],
    ] {
        engine.start();
        engine.stop();
        expect(&events, outcome);
    }
}

/// An aim that waits for the test to name the destination. Also reports what was delivered.
fn slow_aim() -> (
    impl Fn() -> Deliver + Send + Sync + 'static,
    Sender<&'static str>,
    Receiver<String>,
) {
    let (go, go_rx) = channel::<&str>();
    let (tx, delivered) = channel();
    let waiting = Mutex::new((go_rx, tx));
    let aim = move || {
        let (go, tx) = &*waiting.lock().unwrap();
        let (destination, tx) = (go.recv().unwrap(), tx.clone());
        Box::new(move |text: &str| {
            tx.send(format!("{text} to {destination}"))?;
            Ok(Delivery::Confirmed)
        }) as Deliver
    };
    (aim, go, delivered)
}

#[test]
fn a_slow_aim_delays_only_the_delivery() {
    let (aim, go, delivered) = slow_aim();
    let transcribe = |_: &Clip| Ok("text".to_owned());
    let (engine, events) = Engine::new(Box::new(FakeInput::default()), transcribe, aim);
    engine.start();
    expect(&events, &["1 recording"]);
    engine.stop();
    expect(&events, &["1 transcribing", "1 transcribed text"]);
    go.send("the first app").unwrap();
    expect(&events, &["1 delivered"]);
    assert_eq!(
        delivered.recv_timeout(LIMIT).unwrap(),
        "text to the first app"
    );
}

/// Numbers the modes that it picks. The first pick waits for the test.
struct Picks {
    picked: AtomicUsize,
    go: Mutex<Receiver<()>>,
    recorded: Arc<Mutex<Vec<usize>>>,
}

impl PickMode for Picks {
    fn pick(&self) -> Mode {
        let pick = self.picked.fetch_add(1, Ordering::SeqCst) + 1;
        if pick == 1 {
            let _ = self.go.lock().unwrap().recv_timeout(LIMIT);
        }
        Mode::Custom(CustomMode {
            id: pick.to_string(),
            name: String::new(),
            prompt: String::new(),
            examples: Vec::new(),
            context: Default::default(),
            model: Default::default(),
        })
    }

    fn recorded(&self) {
        let last = self.picked.load(Ordering::SeqCst);
        self.recorded.lock().unwrap().push(last);
    }
}

#[test]
fn a_slow_pick_of_the_mode_delays_only_the_announcement() {
    let input = FakeInput {
        cut_off: vec![3],
        ..Default::default()
    };
    let open_now = input.open_now.clone();
    let (go, wait) = channel();
    let recorded = Arc::default();
    let picks = Picks {
        picked: AtomicUsize::new(0),
        go: Mutex::new(wait),
        recorded: Arc::clone(&recorded),
    };
    let transcribe = |_: &Clip| Ok("text".to_owned());
    let (aim, _delivered) = delivery();
    let formatter = Formatter {
        mode: Box::new(picks),
        ..Default::default()
    };
    let (engine, events) = Engine::with_formatter(Box::new(input), formatter, transcribe, aim);

    engine.start();
    let started = Instant::now();
    while open_now.load(Ordering::SeqCst) == 0 {
        assert!(started.elapsed() < LIMIT, "the input waits for the mode");
        std::thread::yield_now();
    }
    assert!(events.try_recv().is_err());
    go.send(()).unwrap();
    engine.cancel();
    for _ in 0..3 {
        engine.start();
        engine.stop();
    }

    let id = |mode: Mode| match mode {
        Mode::Custom(mode) => mode.id,
        other => panic!("{other:?} was not picked"),
    };
    let mut modes = Vec::new();
    loop {
        match events.recv_timeout(LIMIT).unwrap() {
            Event::Recording { take, mode, .. } => {
                modes.push(format!("{} starts {}", take.0, id(mode)))
            }
            Event::Transcribed { take, mode, .. } => {
                modes.push(format!("{} ends {}", take.0, id(mode)))
            }
            Event::Delivered {
                take: TakeId(4), ..
            } => break,
            _ => {}
        }
    }
    modes.sort();
    assert_eq!(
        modes,
        [
            "1 starts 1",
            "2 ends 2",
            "2 starts 2",
            "3 starts 3",
            "4 ends 4",
            "4 starts 4"
        ]
    );
    // Not the first, which was cancelled, nor the third, whose input failed.
    assert_eq!(*recorded.lock().unwrap(), [2, 4]);
}

#[test]
fn shutdown_during_a_slow_aim_delivers_nothing() {
    let input = FakeInput::default();
    let open_now = input.open_now.clone();
    let (aim, go, delivered) = slow_aim();
    let transcribe = |_: &Clip| Ok("text".to_owned());
    let (engine, events) = Engine::new(Box::new(input), transcribe, aim);
    engine.start();
    engine.stop();
    expect(
        &events,
        &["1 recording", "1 transcribing", "1 transcribed text"],
    );
    engine.shutdown();
    // The engine releases the input once it is stopping.
    let deadline = Instant::now() + LIMIT;
    while Arc::strong_count(&open_now) > 1 {
        assert!(Instant::now() < deadline, "the input is still in use");
        std::thread::yield_now();
    }
    go.send("the first app").unwrap();
    expect(&events, &["1 cancelled"]);
    expect_end(&events);
    assert_eq!(delivered.iter().count(), 0);
}

#[test]
fn a_failed_open_leaves_the_engine_ready_to_start() {
    let input = FakeInput {
        unplugged: vec![1],
        ..Default::default()
    };
    let (transcribe, _gate) = gated();
    let (engine, events) = Engine::new(Box::new(input), transcribe, delivery().0);
    engine.start();
    engine.start();
    expect(&events, &["1 Capture failed: unplugged", "2 recording"]);
}

#[test]
fn shutdown_cancels_unfinished_takes_and_releases_everything() {
    let input = FakeInput::default();
    let open_now = input.open_now.clone();
    let (transcribe, gate) = gated();
    let (aim, delivered) = delivery();
    let (engine, events) = Engine::new(Box::new(input), transcribe, aim);

    for _ in 0..2 {
        engine.start();
        engine.stop();
    }
    engine.start();
    assert_eq!(gate.begun.recv_timeout(LIMIT), Ok(1));
    expect(&events, &["1 recording", "1 transcribing"]);
    expect(&events, &["2 recording", "2 transcribing", "3 recording"]);

    engine.shutdown();
    expect(&events, &["3 cancelled"]);
    assert_eq!(open_now.load(Ordering::SeqCst), 0);
    engine.start();
    gate.go.send(()).unwrap();
    expect(&events, &["1 cancelled", "2 cancelled"]);
    expect_end(&events);
    // The worker has dropped the transcriber and the delivery, and with them the other channel ends.
    assert_eq!(gate.begun.iter().count(), 0);
    assert_eq!(delivered.iter().count(), 0);
    engine.start();
    engine.shutdown();
}
