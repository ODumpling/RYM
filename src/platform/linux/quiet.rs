//! Controls the apps that have MPRIS, which is how the media keys reach them on Linux.

use std::time::Duration;

use anyhow::{Context, Result};
use dbus::blocking::stdintf::org_freedesktop_dbus::Properties;
use dbus::blocking::{Connection, Proxy};

use crate::quiet::{NowPlaying, Player};

#[derive(Default)]
struct SystemPlayer {
    /// What played last, by its name on the bus.
    app: Option<String>,
    /// RYM paused it, and it has not played again since.
    paused: bool,
}

pub fn system_player() -> impl Player {
    SystemPlayer::default()
}

/// An app that hangs answers nothing. The others take about a millisecond.
const LIMIT: Duration = Duration::from_secs(1);

const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

impl SystemPlayer {
    fn tell(&self, command: &str) -> Result<()> {
        let app = self.app.as_deref().context("nothing plays")?;
        let bus = Connection::new_session()?;
        Ok(at(&bus, app).method_call(PLAYER, command, ())?)
    }
}

impl Player for SystemPlayer {
    /// An app that RYM paused, for as long as it runs, also if another one plays by now. Else one that
    /// plays.
    fn now_playing(&mut self) -> Result<Option<NowPlaying>> {
        let bus = Connection::new_session()?;
        let (names,): (Vec<String>,) = Proxy::new("org.freedesktop.DBus", "/", LIMIT, &bus)
            .method_call("org.freedesktop.DBus", "ListNames", ())?;
        let paused = self
            .app
            .take()
            .filter(|app| self.paused && names.contains(app));
        self.paused = paused.is_some();
        self.app = paused.or_else(|| {
            let mut names = names.into_iter();
            names.find(|name| name.starts_with("org.mpris.MediaPlayer2.") && plays(&bus, name))
        });
        Ok(self.app.clone().map(|app| NowPlaying {
            playing: plays(&bus, &app),
            app,
        }))
    }

    fn pause(&mut self) -> Result<()> {
        self.tell("Pause")?;
        self.paused = true;
        Ok(())
    }

    fn play(&mut self) -> Result<()> {
        self.paused = false;
        self.tell("Play")
    }
}

fn at<'a>(bus: &'a Connection, app: &'a str) -> Proxy<'a, &'a Connection> {
    bus.with_proxy(app, "/org/mpris/MediaPlayer2", LIMIT)
}

fn plays(bus: &Connection, app: &str) -> bool {
    let status: Result<String, _> = at(bus, app).get(PLAYER, "PlaybackStatus");
    status.is_ok_and(|status| status == "Playing")
}
