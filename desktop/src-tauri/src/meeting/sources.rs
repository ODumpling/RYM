//! What the user sees about each track of a meeting.

use rym::computer;
use rym::meeting::{Event, Track, Why};
use serde::Serialize;

use crate::permissions::Access;

const TRACKS: [Track; 2] = [Track::Microphone, Track::System];

/// The microphone, then the system audio.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Sources([Source; 2]);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    name: &'static str,
    state: State,
    detail: String,
    /// The silence can come from a missing permission, so offer System Settings.
    check_permission: bool,
    #[serde(skip)]
    input: String,
    /// Whether macOS does not say if RYM may record this, and RYM has heard nothing yet.
    #[serde(skip)]
    in_doubt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Starting,
    Recording,
    Silent,
    /// The user paused or muted it.
    Off,
    /// RYM should record it and cannot.
    Missing,
}

impl Sources {
    /// `system` is what macOS says about the system audio.
    pub fn new(system: Access) -> Self {
        let mut sources = Self(["Microphone", "System audio"].map(|name| Source {
            name,
            state: State::Starting,
            detail: "Starting…".into(),
            check_permission: false,
            input: String::new(),
            in_doubt: false,
        }));
        let source = sources.of(Track::System);
        source.in_doubt = system == Access::Unknown;
        if matches!(system, Access::Denied | Access::NotAsked) {
            source.state = State::Missing;
            source.detail = "Not allowed. RYM records only your microphone.".into();
        }
        sources
    }

    /// Returns what the user must know at once.
    pub fn on(&mut self, event: &Event) -> Option<String> {
        let track = match event {
            Event::Audio(buffer) => {
                if buffer.peak() > 0.0 {
                    self.of(buffer.track).in_doubt = false;
                }
                return None;
            }
            Event::Dropped { .. } => return None,
            Event::On { track, .. }
            | Event::Silent { track, .. }
            | Event::Heard { track, .. }
            | Event::Off { track, .. } => *track,
        };
        let source = self.of(track);
        if let Event::On { input, .. } = event {
            source.input = input.clone();
        }
        let (state, detail) = match event {
            Event::Silent { .. } => (
                State::Silent,
                match track {
                    Track::Microphone => {
                        format!(
                            "{} hears nothing. Is it on, and the right one?",
                            source.input
                        )
                    }
                    Track::System if source.in_doubt => {
                        "Nothing to hear. If somebody speaks, macOS may not allow RYM to record it."
                            .into()
                    }
                    Track::System => "Nothing to hear".into(),
                },
            ),
            Event::Off { why, .. } => match why {
                Why::Paused => (State::Off, "Paused".into()),
                Why::Muted => (State::Off, "Muted".into()),
                Why::Stopped => (State::Off, "Stopped".into()),
                Why::InputChanged => (State::Starting, "Changing the input…".into()),
                Why::Lost(problem) => (
                    State::Missing,
                    format!("Not recorded: {problem}. RYM keeps trying."),
                ),
            },
            _ if track == Track::System => (
                State::Recording,
                concat!("What you hear on ", computer!()).into(),
            ),
            _ => (State::Recording, source.input.clone()),
        };
        source.check_permission = state == State::Silent && source.in_doubt;
        source.state = state;
        source.detail = detail;
        (state == State::Missing).then(|| format!("{}. {}", source.name, source.detail))
    }

    fn of(&mut self, track: Track) -> &mut Source {
        let index = TRACKS.iter().position(|other| *other == track);
        &mut self.0[index.expect("every track is listed")]
    }
}

#[cfg(test)]
mod tests {
    use rym::meeting::{Buffer, HostTime};

    use super::*;

    const AT: HostTime = HostTime(0);

    fn on(track: Track) -> Event {
        Event::On {
            track,
            at: AT,
            input: "Headset".into(),
        }
    }

    fn off(track: Track, why: Why) -> Event {
        Event::Off { track, at: AT, why }
    }

    fn audio(track: Track, level: f32) -> Event {
        Event::Audio(Buffer {
            track,
            at: AT,
            samples: vec![level],
        })
    }

    #[test]
    fn each_source_says_whether_it_is_recorded() {
        let mut sources = Sources::new(Access::Allowed);
        let track = Track::Microphone;
        for (event, state, detail) in [
            (on(track), State::Recording, "Headset"),
            (
                Event::Silent { track, since: AT },
                State::Silent,
                "Headset hears nothing. Is it on, and the right one?",
            ),
            (Event::Heard { track, at: AT }, State::Recording, "Headset"),
            (off(track, Why::Muted), State::Off, "Muted"),
            (off(track, Why::Paused), State::Off, "Paused"),
            (on(track), State::Recording, "Headset"),
        ] {
            assert_eq!(sources.on(&event), None, "{event:?}");
            let source = sources.of(track);
            assert_eq!(
                (source.state, &*source.detail),
                (state, detail),
                "{event:?}"
            );
        }
        assert_eq!(sources.of(Track::System).state, State::Starting);
    }

    #[test]
    fn a_lost_source_is_told_at_once() {
        let mut sources = Sources::new(Access::Allowed);
        sources.on(&on(Track::Microphone));
        let lost = Why::Lost("Headset was disconnected".into());
        let told = sources.on(&off(Track::Microphone, lost));
        let text = "Not recorded: Headset was disconnected. RYM keeps trying.";
        assert_eq!(told, Some(format!("Microphone. {text}")));
        assert_eq!(sources.of(Track::Microphone).state, State::Missing);
    }

    #[test]
    fn a_denied_system_audio_stays_missing() {
        for access in [Access::Denied, Access::NotAsked] {
            let mut sources = Sources::new(access);
            sources.on(&on(Track::Microphone));
            assert_eq!(sources.of(Track::System).state, State::Missing);
        }
    }

    #[test]
    fn a_silence_is_in_doubt_only_until_something_was_heard() {
        let track = Track::System;
        let silent = Event::Silent { track, since: AT };
        for (access, heard, doubt) in [
            (Access::Unknown, 0.0, true),
            (Access::Unknown, 0.1, false),
            (Access::Allowed, 0.0, false),
        ] {
            let mut sources = Sources::new(access);
            sources.on(&on(track));
            sources.on(&audio(track, heard));
            sources.on(&silent);
            assert_eq!(sources.of(track).check_permission, doubt);
            sources.on(&Event::Heard { track, at: AT });
            assert!(!sources.of(track).check_permission);
        }
    }
}
