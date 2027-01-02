//! Keeps the Mac quiet while a take records.
//!
//! What plays in an app with media controls, such as Spotify or a video in a browser, pauses. The
//! output is muted too, for sound that has no such controls, such as a call, and until the pause comes
//! into effect.

use std::ffi::c_void;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

use crate::audio::{Clip, Level, Recording, Sound, Source, mute_output};

/// A source that makes the Mac quiet for each take.
pub fn quiet(source: impl Source + 'static) -> impl Source {
    let pauser = Pauser::new(SystemPlayer);
    Quiet {
        source,
        hush: move || {
            let paused = pauser.pause();
            let muted = mute_output()
                .inspect_err(|error| eprintln!("cannot mute the other sound: {error:#}"));
            (muted, paused)
        },
    }
}

/// `hush` returns what ends the silence when dropped.
pub struct Quiet<S, F> {
    pub source: S,
    pub hush: F,
}

impl<S, F, H> Source for Quiet<S, F>
where
    S: Source,
    F: FnMut() -> H + Send,
    H: 'static,
{
    fn open(&mut self) -> Result<Box<dyn Recording>> {
        // Before the microphone opens, so that it does not hear the other sound.
        let hush = (self.hush)();
        Ok(Box::new(QuietTake {
            recording: self.source.open()?,
            _hush: hush,
        }))
    }
}

/// The fields drop in this order: the microphone closes before the sound is back.
struct QuietTake<H> {
    recording: Box<dyn Recording>,
    _hush: H,
}

impl<H> Recording for QuietTake<H> {
    fn level(&self) -> Level {
        self.recording.level()
    }

    fn sound(&self) -> Sound {
        self.recording.sound()
    }

    fn finish(self: Box<Self>) -> Result<Clip> {
        let Self { recording, _hush } = *self;
        recording.finish()
    }
}

/// The app that the media keys control.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct NowPlaying {
    pub app: String,
    pub playing: bool,
}

pub trait Player: Send {
    fn now_playing(&mut self) -> Result<Option<NowPlaying>>;
    fn pause(&mut self) -> Result<()>;
    fn play(&mut self) -> Result<()>;
}

enum Order {
    Pause,
    Resume,
    Quit,
}

/// Pauses in a thread of its own, because asking macOS what plays would delay the microphone.
pub struct Pauser {
    orders: Sender<Order>,
    worker: Option<JoinHandle<()>>,
}

/// Dropping it has the app play again, if it played before.
pub struct Paused(Sender<Order>);

impl Pauser {
    pub fn new(player: impl Player + 'static) -> Self {
        let (orders, received) = channel();
        let worker = thread::spawn(move || follow(player, received));
        Self {
            orders,
            worker: Some(worker),
        }
    }

    pub fn pause(&self) -> Paused {
        let _ = self.orders.send(Order::Pause);
        Paused(self.orders.clone())
    }
}

impl Drop for Paused {
    fn drop(&mut self) {
        let _ = self.0.send(Order::Resume);
    }
}

/// Waits, so that nothing stays paused when RYM quits.
impl Drop for Pauser {
    fn drop(&mut self) {
        let _ = self.orders.send(Order::Quit);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// An app can take this long to say that it plays again.
const SETTLED: Duration = Duration::from_secs(2);

fn follow(mut player: impl Player, orders: Receiver<Order>) {
    let mut paused: Option<String> = None;
    let mut resumed: Option<(String, Instant)> = None;
    for order in orders {
        let done = match order {
            Order::Pause => pause(&mut player, &mut paused, resumed.take()),
            Order::Resume | Order::Quit => resume(&mut player, &mut paused, &mut resumed),
        };
        if let Err(error) = done {
            eprintln!("cannot control what plays: {error:#}");
        }
        if matches!(order, Order::Quit) {
            return;
        }
    }
}

fn pause(
    player: &mut impl Player,
    paused: &mut Option<String>,
    resumed: Option<(String, Instant)>,
) -> Result<()> {
    let app = match resumed {
        Some((app, at)) if at.elapsed() < SETTLED => Some(app),
        _ => player
            .now_playing()?
            .and_then(|now| now.playing.then_some(now.app)),
    };
    if let Some(app) = app {
        player.pause()?;
        *paused = Some(app);
    }
    Ok(())
}

fn resume(
    player: &mut impl Player,
    paused: &mut Option<String>,
    resumed: &mut Option<(String, Instant)>,
) -> Result<()> {
    let Some(app) = paused.take() else {
        return Ok(());
    };
    // Another app would start instead if this one quit meanwhile.
    if player.now_playing()?.is_some_and(|now| now.app == app) {
        player.play()?;
        *resumed = Some((app, Instant::now()));
    }
    Ok(())
}

/// Uses the private framework behind the media keys, because macOS has no public way to pause other
/// apps.
struct SystemPlayer;

/// Since macOS 15.4, only programs of Apple may ask what plays. `osascript` is one.
const ASK: &str = "
    ObjC.import('Foundation');
    $.NSBundle.bundleWithPath('/System/Library/PrivateFrameworks/MediaRemote.framework').load;
    const request = $.NSClassFromString('MRNowPlayingRequest');
    const app = ObjC.unwrap(request.localNowPlayingPlayerPath.client.bundleIdentifier);
    JSON.stringify(app ? { app, playing: Boolean(request.localIsPlaying) } : null);
";

/// It takes about 60 ms.
const ASK_LIMIT: Duration = Duration::from_secs(2);

impl Player for SystemPlayer {
    fn now_playing(&mut self) -> Result<Option<NowPlaying>> {
        let mut child = Command::new("/usr/bin/osascript")
            .args(["-l", "JavaScript", "-e", ASK])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("cannot start osascript")?;
        let started = Instant::now();
        while child.try_wait()?.is_none() {
            if started.elapsed() > ASK_LIMIT {
                let _ = child.kill();
                let _ = child.wait();
                bail!("macOS does not say what plays");
            }
            thread::sleep(Duration::from_millis(5));
        }
        let output = child.wait_with_output()?;
        ensure!(output.status.success(), "macOS does not say what plays");
        Ok(serde_json::from_slice(&output.stdout)?)
    }

    fn pause(&mut self) -> Result<()> {
        send(1)
    }

    fn play(&mut self) -> Result<()> {
        send(0)
    }
}

type SendCommand = unsafe extern "C" fn(command: u32, options: *const c_void) -> bool;

fn send(command: u32) -> Result<()> {
    static SEND: OnceLock<Option<SendCommand>> = OnceLock::new();
    let send = SEND.get_or_init(|| unsafe {
        let path = c"/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote";
        let framework = libc::dlopen(path.as_ptr(), libc::RTLD_LAZY);
        if framework.is_null() {
            return None;
        }
        let symbol = libc::dlsym(framework, c"MRMediaRemoteSendCommand".as_ptr());
        (!symbol.is_null()).then(|| std::mem::transmute::<*mut c_void, SendCommand>(symbol))
    });
    let send = send.context("this macOS has no media controls")?;
    ensure!(
        unsafe { send(command, std::ptr::null()) },
        "macOS refused the command"
    );
    Ok(())
}
