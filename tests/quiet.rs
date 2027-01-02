use std::sync::{Arc, Mutex};

use anyhow::{Result, bail};
use rym::audio::{Clip, Recording, Source, mute_output};
use rym::quiet::{NowPlaying, Pauser, Player, Quiet};

type Log = Arc<Mutex<Vec<&'static str>>>;

/// Logs its message when dropped.
struct Logs(Log, &'static str);

impl Drop for Logs {
    fn drop(&mut self) {
        self.0.lock().unwrap().push(self.1);
    }
}

struct Input {
    log: Log,
    unplugged: bool,
}

impl Source for Input {
    fn open(&mut self) -> Result<Box<dyn Recording>> {
        if self.unplugged {
            bail!("unplugged");
        }
        self.log.lock().unwrap().push("open");
        Ok(Box::new(Logs(self.log.clone(), "close")))
    }
}

impl Recording for Logs {
    fn finish(self: Box<Self>) -> Result<Clip> {
        Clip::from_interleaved(&[0.5], 1, Clip::RATE)
    }
}

/// What happens from the start to the end of a take.
fn take(unplugged: bool, end: fn(Box<dyn Recording>)) -> Vec<&'static str> {
    let log = Log::default();
    let hushing = log.clone();
    let mut source = Quiet {
        source: Input {
            log: log.clone(),
            unplugged,
        },
        hush: move || {
            hushing.lock().unwrap().push("hush");
            Logs(hushing.clone(), "end")
        },
    };
    if let Ok(recording) = source.open() {
        log.lock().unwrap().push("record");
        end(recording);
    }
    let log = log.lock().unwrap();
    log.clone()
}

#[test]
fn the_mac_is_quiet_for_exactly_as_long_as_a_take_is_open() {
    let whole = ["hush", "open", "record", "close", "end"];
    let finish = |recording: Box<dyn Recording>| assert!(recording.finish().is_ok());
    assert_eq!(take(false, finish), whole);
    assert_eq!(take(false, drop), whole);
    assert_eq!(take(true, drop), ["hush", "end"]);
}

/// An app that plays or not. It logs the commands that it gets.
#[derive(Clone)]
struct FakePlayer {
    now: Arc<Mutex<Option<NowPlaying>>>,
    log: Log,
}

impl FakePlayer {
    fn new(playing: bool) -> Self {
        let now = NowPlaying {
            app: "music".into(),
            playing,
        };
        Self {
            now: Arc::new(Mutex::new(Some(now))),
            log: Log::default(),
        }
    }

    fn log(&self) -> Vec<&'static str> {
        self.log.lock().unwrap().clone()
    }
}

/// It never says that it plays again, like an app that is slow to say so.
impl Player for FakePlayer {
    fn now_playing(&mut self) -> Result<Option<NowPlaying>> {
        Ok(self.now.lock().unwrap().clone())
    }

    fn pause(&mut self) -> Result<()> {
        self.log.lock().unwrap().push("pause");
        if let Some(now) = &mut *self.now.lock().unwrap() {
            now.playing = false;
        }
        Ok(())
    }

    fn play(&mut self) -> Result<()> {
        self.log.lock().unwrap().push("play");
        Ok(())
    }
}

#[test]
fn what_plays_pauses_for_each_take_also_if_they_follow_at_once() {
    let player = FakePlayer::new(true);
    let pauser = Pauser::new(player.clone());
    drop(pauser.pause());
    drop(pauser.pause());
    drop(pauser);
    assert_eq!(player.log(), ["pause", "play", "pause", "play"]);
}

#[test]
fn what_the_user_paused_stays_paused() {
    let player = FakePlayer::new(false);
    let pauser = Pauser::new(player.clone());
    drop(pauser.pause());
    drop(pauser);
    assert!(player.log().is_empty());
}

#[test]
fn no_other_app_starts_if_the_paused_one_quit() {
    for other in [None, Some("radio")] {
        let player = FakePlayer::new(true);
        let pauser = Pauser::new(player.clone());
        let paused = pauser.pause();
        while player.log().is_empty() {
            std::thread::yield_now();
        }
        *player.now.lock().unwrap() = other.map(|app| NowPlaying {
            app: app.into(),
            playing: false,
        });
        drop(paused);
        drop(pauser);
        assert_eq!(player.log(), ["pause"]);
    }
}

#[test]
fn quitting_during_a_take_lets_the_app_play_on() {
    let player = FakePlayer::new(true);
    let pauser = Pauser::new(player.clone());
    let paused = pauser.pause();
    drop(pauser);
    assert_eq!(player.log(), ["pause", "play"]);
    drop(paused);
}

/// Run it with `cargo test --test quiet -- --ignored`.
#[test]
#[ignore = "mutes this Mac for a moment, and needs an unmuted output that can be muted"]
fn mutes_the_output_of_this_mac() {
    let started = std::time::Instant::now();
    let muted = mute_output().unwrap();
    eprintln!("muted after {:?}", started.elapsed());
    assert!(muted.is_some(), "it was muted before");
    assert!(mute_output().unwrap().is_none());
    drop(muted);
    assert!(mute_output().unwrap().is_some());
}
