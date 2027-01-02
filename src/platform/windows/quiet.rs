//! Controls the apps that show what they play to Windows, which is how the media keys reach them.

use std::sync::mpsc::channel;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::core::RuntimeType;
use windows_future::IAsyncOperation;

use crate::quiet::{NowPlaying, Player};

#[derive(Default)]
struct SystemPlayer {
    /// What played last, by the name that Windows has for the app.
    app: Option<String>,
    /// RYM paused it, and it has not played again since.
    paused: bool,
}

pub fn system_player() -> impl Player {
    SystemPlayer::default()
}

/// An app that hangs answers nothing. The others take some milliseconds.
const LIMIT: Duration = Duration::from_secs(1);

impl SystemPlayer {
    fn session(&self) -> Result<Session> {
        let mut sessions = sessions()?.into_iter();
        let app = self.app.as_deref();
        let found = sessions.find(|(name, _)| Some(name.as_str()) == app);
        Ok(found.context("nothing plays")?.1)
    }
}

impl Player for SystemPlayer {
    /// An app that RYM paused, for as long as it runs, also if another one plays by now. Else one that
    /// plays.
    fn now_playing(&mut self) -> Result<Option<NowPlaying>> {
        let sessions = sessions()?;
        let paused = self.app.take().filter(|_| self.paused);
        let paused = sessions
            .iter()
            .find(|(app, _)| Some(app) == paused.as_ref());
        self.paused = paused.is_some();
        let now = paused.or_else(|| sessions.iter().find(|(_, session)| plays(session)));
        self.app = now.map(|(app, _)| app.clone());
        Ok(now.map(|(app, session)| NowPlaying {
            app: app.clone(),
            playing: plays(session),
        }))
    }

    fn pause(&mut self) -> Result<()> {
        let done = answer(self.session()?.TryPauseAsync()?)?;
        ensure!(done, "the app does not pause");
        self.paused = true;
        Ok(())
    }

    fn play(&mut self) -> Result<()> {
        self.paused = false;
        let done = answer(self.session()?.TryPlayAsync()?)?;
        ensure!(done, "the app does not play on");
        Ok(())
    }
}

/// The apps with media controls, and their names.
fn sessions() -> Result<Vec<(String, Session)>> {
    super::use_com()?;
    let sessions = answer(Manager::RequestAsync()?)?.GetSessions()?;
    let named = |session: Session| {
        let app = session.SourceAppUserModelId().ok()?;
        Some((app.to_string(), session))
    };
    Ok(sessions.into_iter().filter_map(named).collect())
}

fn plays(session: &Session) -> bool {
    let status = session
        .GetPlaybackInfo()
        .and_then(|now| now.PlaybackStatus());
    status == Ok(Status::Playing)
}

fn answer<T: RuntimeType + Send + 'static>(asked: IAsyncOperation<T>) -> Result<T> {
    let (sender, answer) = channel();
    asked.when(move |result| drop(sender.send(result)))?;
    let answer = answer.recv_timeout(LIMIT);
    Ok(answer.context("the app with the sound does not respond")??)
}
