//! Starts, shows and ends a meeting. It has no way to paste: nothing here reaches `rym::paste`.
//!
//! A small window shows the meeting for as long as it runs. It never takes the keyboard.

mod dump;
mod sources;

use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use dispatch2::MainThreadBound;
use objc2::MainThreadMarker;
use rym::archive::{Ended, Room};
use rym::meeting::{self, CoreAudio, Event, Events, Track};
use serde::Serialize;
use tauri::utils::config::BackgroundThrottlingPolicy;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

use crate::archive::{self, Recording};
use crate::panel::{self, Panel, Place};
use crate::permissions::{self, Access, Permission};
use crate::{dictation, microphone, place};

use self::dump::Dump;
use self::sources::Sources;

/// The window, and the event that every window gets with the new [`View`].
const MEETING: &str = "meeting";

/// The longest that RYM waits for Core Audio before it quits. macOS releases the rest.
const RELEASE: Duration = Duration::from_secs(3);

#[derive(Default)]
pub struct Meetings(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    phase: Phase,
    /// Why there is no meeting, or no longer.
    problem: Option<String>,
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    /// Asks for the permissions.
    Starting,
    Running(Box<Running>),
    /// The app is exiting, so nothing may start.
    Quitting,
}

struct Running {
    meeting: meeting::Meeting,
    sources: Sources,
    paused: bool,
    muted: bool,
    stopping: bool,
    /// Whether it began with a call, and so ends with it.
    by_call: bool,
    /// The disk has room only for this long.
    left: Option<Duration>,
    clock: Clock,
    /// The loudest sample of each track since the window last asked.
    microphone: f32,
    system: f32,
}

/// Counts the time without the pauses.
struct Clock {
    counted: Duration,
    since: Option<Instant>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct View {
    pub stage: Stage,
    pub muted: bool,
    problem: Option<String>,
    /// What can soon end the meeting.
    warning: Option<String>,
    sources: Option<Sources>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Stage {
    Idle,
    Starting,
    Recording,
    Paused,
}

#[derive(Serialize)]
pub struct Sound {
    seconds: u64,
    microphone: f32,
    system: f32,
}

pub struct Window(MainThreadBound<Panel>);

/// Call it on the main thread.
pub fn create(app: &AppHandle) -> Result<()> {
    let main = MainThreadMarker::new().context("not on the main thread")?;
    let page = WebviewUrl::App("meeting.html".into());
    let window = WebviewWindowBuilder::new(app, MEETING, page)
        .visible(false)
        .focused(false)
        .accept_first_mouse(true)
        .background_throttling(BackgroundThrottlingPolicy::Disabled)
        .build()?;
    let panel = Panel::adopt(&window, "RYM Meeting", Place::Corner, main)?;
    app.manage(Window(MainThreadBound::new(panel, main)));
    Ok(())
}

impl Meetings {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap()
    }

    pub fn view(&self) -> View {
        let Inner { phase, problem } = &*self.lock();
        let mut view = View {
            stage: Stage::Idle,
            muted: false,
            problem: problem.clone(),
            warning: None,
            sources: None,
        };
        match phase {
            Phase::Idle | Phase::Quitting => {}
            Phase::Starting => view.stage = Stage::Starting,
            Phase::Running(running) => {
                view.stage = if running.paused {
                    Stage::Paused
                } else {
                    Stage::Recording
                };
                view.muted = running.muted;
                view.warning = running.left.map(warning);
                view.sources = Some(running.sources.clone());
            }
        }
        view
    }

    /// Changes the meeting, if there is one.
    fn change(&self, app: &AppHandle, change: impl FnOnce(&mut Running)) {
        if let Phase::Running(running) = &mut self.lock().phase {
            change(running);
        }
        publish(app);
    }

    pub fn toggle_pause(&self, app: &AppHandle) {
        self.change(app, |running| running.pause(!running.paused));
    }

    pub fn toggle_mute(&self, app: &AppHandle) {
        self.change(app, |running| running.mute(!running.muted));
    }

    /// Whether a meeting goes on that began with a call.
    pub fn follows_call(&self) -> bool {
        matches!(&self.lock().phase, Phase::Running(running) if running.by_call && !running.stopping)
    }

    /// Releases both sources before the app exits.
    pub fn release(&self) {
        let asked = Instant::now();
        loop {
            match &mut self.lock().phase {
                Phase::Running(running) if asked.elapsed() < RELEASE => running.stop(),
                phase => {
                    *phase = Phase::Quitting;
                    return;
                }
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn warning(left: Duration) -> String {
    let minutes = left.as_secs().div_ceil(60);
    let unit = if minutes == 1 { "minute" } else { "minutes" };
    format!("The disk is almost full. It has room for {minutes} more {unit} of this meeting.")
}

impl Running {
    /// Returns what the user must know at once.
    fn on(&mut self, event: &Event) -> Option<String> {
        if let Event::Audio(buffer) = event {
            let peak = match buffer.track {
                Track::Microphone => &mut self.microphone,
                Track::System => &mut self.system,
            };
            *peak = peak.max(buffer.peak());
        }
        self.sources.on(event)
    }

    fn pause(&mut self, paused: bool) {
        if paused {
            self.meeting.pause();
        } else {
            self.meeting.resume();
        }
        self.paused = paused;
        self.clock.run(!paused);
    }

    fn mute(&mut self, muted: bool) {
        if muted {
            self.meeting.mute();
        } else {
            self.meeting.unmute();
        }
        self.muted = muted;
    }

    fn stop(&mut self) {
        if !std::mem::replace(&mut self.stopping, true) {
            self.meeting.stop();
        }
    }
}

impl Clock {
    fn run(&mut self, runs: bool) {
        self.counted = self.elapsed();
        self.since = runs.then(Instant::now);
    }

    fn elapsed(&self) -> Duration {
        self.counted + self.since.map_or(Duration::ZERO, |since| since.elapsed())
    }
}

/// Starts a meeting, or ends the one that runs.
pub fn toggle(app: &AppHandle) {
    match app.state::<Meetings>().view().stage {
        Stage::Idle => start(app, false),
        Stage::Starting => {}
        Stage::Recording | Stage::Paused => stop(app),
    }
}

/// Asks for what is not allowed yet, then records. Does nothing if a meeting runs.
fn start(app: &AppHandle, by_call: bool) {
    match &mut *app.state::<Meetings>().lock() {
        inner @ Inner {
            phase: Phase::Idle, ..
        } => {
            *inner = Inner {
                phase: Phase::Starting,
                problem: None,
            }
        }
        _ => return,
    }
    publish(app);
    let app = app.clone();
    thread::spawn(move || {
        let ended = open(&app, by_call).and_then(|opened| record(&app, opened));
        match &mut *app.state::<Meetings>().lock() {
            Inner {
                phase: Phase::Quitting,
                ..
            } => {}
            inner => {
                *inner = Inner {
                    phase: Phase::Idle,
                    problem: ended.as_ref().err().map(|error| format!("{error:#}")),
                }
            }
        }
        publish(&app);
        if ended.is_err() {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || place::open(&handle, place::MEETINGS));
        }
    });
}

/// Records a call, unless the user records already. Returns false while the last meeting still ends, and
/// then needs another try.
pub fn start_for_call(app: &AppHandle) -> bool {
    let is_ending = matches!(
        &app.state::<Meetings>().lock().phase,
        Phase::Running(running) if running.stopping
    );
    if !is_ending {
        start(app, true);
    }
    !is_ending
}

pub fn stop(app: &AppHandle) {
    app.state::<Meetings>().change(app, Running::stop);
}

/// Returns nothing if the user does not want the meeting after all, or quits.
fn open(app: &AppHandle, by_call: bool) -> Result<Option<(Events, Recording)>> {
    if !archive::explain(app, place::MEETINGS, "Start Meeting") {
        return Ok(None);
    }
    let wanted = [Permission::Microphone, Permission::SystemAudio];
    let [microphone, system] = permissions::request_all(app, wanted)?;
    if microphone != Access::Allowed {
        bail!("RYM is not allowed to use the microphone. Allow it under Permissions below.");
    }
    let tracks: &[Track] = match system {
        Access::Allowed | Access::Unknown => &[Track::Microphone, Track::System],
        Access::Denied | Access::NotAsked => &[Track::Microphone],
    };
    let state = app.state::<Meetings>();
    let mut inner = state.lock();
    // RYM can have begun to quit since.
    if !matches!(inner.phase, Phase::Starting) {
        return Ok(None);
    }
    let recording = archive::record(app)?;
    let handle = app.clone();
    let inputs = CoreAudio {
        microphone: Box::new(move || microphone::chosen(&handle)),
    };
    let (meeting, events) = meeting::Meeting::start(Box::new(inputs), tracks);
    inner.phase = Phase::Running(Box::new(Running {
        meeting,
        sources: Sources::new(system),
        paused: false,
        muted: false,
        stopping: false,
        by_call,
        left: None,
        clock: Clock {
            counted: Duration::ZERO,
            since: Some(Instant::now()),
        },
        microphone: 0.0,
        system: 0.0,
    }));
    drop(inner);
    recording.follow(app);
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || handle.state::<Window>().panel().aim());
    publish(app);
    Ok(Some((events, recording)))
}

/// Saves the meeting until its end.
fn record(app: &AppHandle, opened: Option<(Events, Recording)>) -> Result<()> {
    let Some((mut events, mut recording)) = opened else {
        return Ok(());
    };
    let saved = follow(app, &mut events, &mut recording);
    if saved.is_err() {
        // Nobody saves it any more, so both inputs must be released first.
        app.state::<Meetings>().change(app, Running::stop);
        events.for_each(drop);
    }
    let ended = if saved.is_ok() {
        Ended::Stopped
    } else {
        Ended::Disk
    };
    let ended = recording.end(app, ended);
    saved?;
    ended.context("RYM could not save the end of the meeting. What it saved is in Meetings")?;
    match &app.state::<Meetings>().lock().phase {
        Phase::Running(running) if !running.stopping => {
            bail!("The meeting stopped unexpectedly. RYM saved it until then.")
        }
        _ => Ok(()),
    }
}

fn follow(app: &AppHandle, events: &mut Events, recording: &mut Recording) -> Result<()> {
    let mut dump = Dump::new()?;
    for event in events {
        if let Some(dump) = &mut dump {
            dump.write(&event)?;
        }
        let saved = recording.on(app, &event).context(
            "RYM could not save more of the meeting, and stopped it. What it saved is in Meetings",
        )?;
        let left = match saved {
            Some(Room::Full) => bail!(
                "The disk is almost full, so RYM stopped the meeting. What it recorded is saved."
            ),
            Some(Room::Low(left)) => Some(Some(left)),
            Some(Room::Enough) => Some(None),
            None => None,
        };
        let mut news = Vec::new();
        let mut changed = !matches!(event, Event::Audio(_) | Event::Dropped { .. });
        if let Phase::Running(running) = &mut app.state::<Meetings>().lock().phase {
            news.extend(running.on(&event));
            if let Some(left) = left {
                if running.left.is_none() {
                    news.extend(left.map(warning));
                }
                changed |= running.left.map(warning) != left.map(warning);
                running.left = left;
            }
        }
        for news in news {
            let _ = app.run_on_main_thread(move || panel::announce(&news));
        }
        if changed {
            publish(app);
        }
    }
    Ok(())
}

/// Shows the meeting at the time the main thread gets to it, so the last change always wins.
fn publish(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let view = handle.state::<Meetings>().view();
        if matches!(view.stage, Stage::Idle | Stage::Starting) {
            handle.state::<Window>().panel().hide();
        }
        let _ = handle.emit(MEETING, view);
    });
    // The menu bar shows both.
    dictation::publish(app);
}

impl Window {
    fn panel(&self) -> &Panel {
        let main = MainThreadMarker::new().expect("the window changes on the main thread");
        self.0.get(main)
    }
}

#[tauri::command]
pub fn meeting(meetings: State<Meetings>) -> View {
    meetings.view()
}

#[tauri::command]
pub fn start_meeting(app: AppHandle) {
    start(&app, false);
}

#[tauri::command]
pub fn pause_meeting(app: AppHandle, meetings: State<Meetings>, paused: bool) {
    meetings.change(&app, |running| running.pause(paused));
}

#[tauri::command]
pub fn mute_meeting(app: AppHandle, meetings: State<Meetings>, muted: bool) {
    meetings.change(&app, |running| running.mute(muted));
}

#[tauri::command]
pub fn stop_meeting(app: AppHandle) {
    stop(&app);
}

/// How the meeting goes, or nothing without one.
#[tauri::command]
pub fn meeting_sound(meetings: State<Meetings>) -> Option<Sound> {
    let Phase::Running(running) = &mut meetings.lock().phase else {
        return None;
    };
    Some(Sound {
        seconds: running.clock.elapsed().as_secs(),
        microphone: std::mem::take(&mut running.microphone),
        system: std::mem::take(&mut running.system),
    })
}

/// The page has drawn the meeting at this size.
#[tauri::command]
pub fn meeting_drawn(meetings: State<Meetings>, window: State<Window>, width: f64, height: f64) {
    if matches!(meetings.view().stage, Stage::Recording | Stage::Paused) {
        window.panel().show(width, height, true);
    }
}

/// The user drags the window.
#[tauri::command]
pub fn meeting_shifted(window: State<Window>, right: f64, down: f64) {
    window.panel().shift(right, down);
}
