//! What the menu bar and Settings say about dictation.

use std::collections::BTreeSet;

use rym::engine::{Event, TakeId};
use rym::paste::{Delivery, Skipped};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Status {
    /// Dictation cannot run until each problem is solved and every permission is there.
    SetupRequired {
        problems: Vec<String>,
    },
    /// Dictation cannot run until RYM is opened again.
    RelaunchRequired,
    Starting,
    Ready,
    Recording,
    Processing,
    Paused,
    /// A take failed since the last recording began. The next one can still succeed.
    Error {
        message: String,
    },
}

/// The takes of a running engine.
#[derive(Default)]
pub struct Takes {
    paused: bool,
    recording: Option<TakeId>,
    processing: BTreeSet<TakeId>,
    error: Option<String>,
}

impl Takes {
    pub fn new(paused: bool) -> Self {
        Self {
            paused,
            ..Self::default()
        }
    }

    pub fn on(&mut self, event: Event) {
        match event {
            Event::Recording { take, .. } => {
                self.recording = Some(take);
                self.error = None;
            }
            Event::Transcribing { take, .. } => {
                self.recording = None;
                self.processing.insert(take);
            }
            Event::Context { .. }
            | Event::Transcribed { .. }
            | Event::Formatting { .. }
            | Event::Formatted { .. } => {}
            Event::Cancelled { take } | Event::NoSpeech { take } => self.end(take),
            Event::Delivered { take, delivery, .. } => {
                self.end(take);
                match delivery {
                    // Many apps do not show their text to others, so the text has usually arrived.
                    Delivery::Confirmed | Delivery::Unconfirmed => {}
                    Delivery::Skipped(Skipped::FocusChanged) => {
                        self.error = Some("RYM did not paste, because the focus changed.".into());
                    }
                    Delivery::Skipped(Skipped::SecureField) => {
                        self.error = Some("RYM does not paste into password fields.".into());
                    }
                    Delivery::Skipped(Skipped::SelectionTruncated) => {
                        self.error = Some(
                            "RYM did not paste, because the selected text is too long.".into(),
                        );
                    }
                }
            }
            Event::Failed { take, error, .. } => {
                self.end(take);
                self.error = Some(format!("{error:#}"));
            }
            Event::Paused => self.paused = true,
            Event::Resumed => self.paused = false,
        }
    }

    fn end(&mut self, take: TakeId) {
        self.processing.remove(&take);
        self.recording.take_if(|recording| *recording == take);
    }

    /// Whether a take is recorded or processed.
    pub fn any(&self) -> bool {
        self.recording.is_some() || !self.processing.is_empty()
    }

    pub fn status(&self) -> Status {
        if self.recording.is_some() {
            Status::Recording
        } else if self.paused {
            Status::Paused
        } else if !self.processing.is_empty() {
            Status::Processing
        } else if let Some(message) = self.error.clone() {
            Status::Error { message }
        } else {
            Status::Ready
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use anyhow::anyhow;
    use rym::audio::{Level, Sound};
    use rym::engine::Stage;
    use rym::mode::Mode;

    use super::*;

    const TIME: Duration = Duration::ZERO;

    fn recording(take: u64) -> Event {
        Event::Recording {
            take: TakeId(take),
            mode: Mode::Plain,
            opened_in: TIME,
            level: Level::default(),
            sound: Sound::default(),
        }
    }

    fn transcribing(take: u64) -> Event {
        Event::Transcribing {
            take: TakeId(take),
            audio: TIME,
        }
    }

    fn delivered(take: u64, delivery: Delivery) -> Event {
        Event::Delivered {
            take: TakeId(take),
            delivery,
            latency: TIME,
        }
    }

    fn failed(take: u64) -> Event {
        Event::Failed {
            take: TakeId(take),
            stage: Stage::Capture,
            error: anyhow!("unplugged"),
        }
    }

    fn error(message: &str) -> Status {
        Status::Error {
            message: message.into(),
        }
    }

    #[test]
    fn status_follows_the_takes() {
        let take = TakeId;
        let mut takes = Takes::default();
        assert_eq!(takes.status(), Status::Ready);
        for (event, status) in [
            (recording(1), Status::Recording),
            (transcribing(1), Status::Processing),
            (recording(2), Status::Recording),
            (delivered(1, Delivery::Unconfirmed), Status::Recording),
            (transcribing(2), Status::Processing),
            (Event::NoSpeech { take: take(2) }, Status::Ready),
            (recording(3), Status::Recording),
            (Event::Cancelled { take: take(3) }, Status::Ready),
            // A failure stays until the next recording, and does not hide a newer one.
            (failed(4), error("unplugged")),
            (recording(5), Status::Recording),
            (transcribing(5), Status::Processing),
            (recording(6), Status::Recording),
            (
                delivered(5, Delivery::Skipped(Skipped::SecureField)),
                Status::Recording,
            ),
            (
                Event::Cancelled { take: take(6) },
                error("RYM does not paste into password fields."),
            ),
            (recording(7), Status::Recording),
            (transcribing(7), Status::Processing),
            (Event::Paused, Status::Paused),
            (delivered(7, Delivery::Confirmed), Status::Paused),
            (Event::Resumed, Status::Ready),
        ] {
            let step = format!("{event:?}");
            takes.on(event);
            assert_eq!(takes.status(), status, "after {step}");
        }

        // A pause hides a take that is still processed.
        takes.on(transcribing(8));
        takes.on(Event::Paused);
        assert_eq!(takes.status(), Status::Paused);
        assert!(takes.any());
        takes.on(delivered(8, Delivery::Confirmed));
        assert!(!takes.any());
    }
}
