//! What the overlay has to say about each take.

use std::collections::BTreeMap;
use std::time::Instant;

use rym::audio::Level;
use rym::engine::{Event, Stage, TakeId};
use rym::paste::{Delivery, Skipped};
use serde::Serialize;

/// The takes that still have something to show. The newest one is shown, so an older take can never
/// hide it.
#[derive(Default)]
pub struct Takes(BTreeMap<TakeId, Take>);

enum Take {
    Recording { since: Instant, level: Level },
    Transcribing,
    Pasting { text: String },
    Ended(Notice),
}

enum Notice {
    NoSpeech,
    /// The text has usually arrived, because many apps do not show their text to others.
    Unconfirmed {
        text: String,
    },
    NotPasted {
        reason: String,
        text: String,
    },
    Failed {
        title: &'static str,
        reason: String,
    },
}

/// What the page draws.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum View {
    Hidden,
    Recording,
    Transcribing,
    Pasting,
    #[serde(rename_all = "camelCase")]
    Notice {
        title: &'static str,
        detail: String,
        can_copy: bool,
        /// Goes away by itself after a while.
        brief: bool,
    },
}

impl Takes {
    pub fn on(&mut self, event: &Event) {
        match event {
            Event::Recording { take, level, .. } => {
                // The user has moved on, so keep only what would otherwise be lost.
                self.0.retain(|_, take| match take {
                    Take::Ended(notice) => matches!(notice, Notice::NotPasted { .. }),
                    _ => true,
                });
                let since = Instant::now();
                let level = level.clone();
                self.0.insert(*take, Take::Recording { since, level });
            }
            Event::Transcribing { take, .. } => {
                self.0.insert(*take, Take::Transcribing);
            }
            Event::Transcribed { take, text, .. } => {
                let text = text.clone();
                self.0.insert(*take, Take::Pasting { text });
            }
            Event::Cancelled { take } => {
                self.0.remove(take);
            }
            Event::NoSpeech { take } => self.end(*take, Notice::NoSpeech),
            Event::Delivered { take, delivery, .. } => {
                let text = self.take_text(*take);
                let not_pasted = |reason: &str| Notice::NotPasted {
                    reason: reason.into(),
                    text: text.clone(),
                };
                let notice = match delivery {
                    Delivery::Confirmed => return,
                    Delivery::Skipped(Skipped::FocusChanged) => {
                        not_pasted("The focus moved while you dictated.")
                    }
                    Delivery::Skipped(Skipped::SecureField) => {
                        not_pasted("RYM does not paste into password fields.")
                    }
                    Delivery::Unconfirmed => Notice::Unconfirmed { text },
                };
                self.end(*take, notice);
            }
            Event::Failed { take, stage, error } => {
                let reason = format!("{error:#}");
                let failed = |title, reason| Notice::Failed { title, reason };
                let notice = match stage {
                    Stage::Capture => failed("Could not record", reason),
                    Stage::Transcription => failed("Could not transcribe", reason),
                    Stage::Delivery => Notice::NotPasted {
                        reason,
                        text: self.take_text(*take),
                    },
                };
                self.end(*take, notice);
            }
            Event::Paused | Event::Resumed => {}
        }
    }

    fn end(&mut self, take: TakeId, notice: Notice) {
        self.0.insert(take, Take::Ended(notice));
    }

    fn take_text(&mut self, take: TakeId) -> String {
        match self.0.remove(&take) {
            Some(Take::Pasting { text }) => text,
            _ => String::new(),
        }
    }

    pub fn newest(&self) -> Option<TakeId> {
        Some(*self.0.last_key_value()?.0)
    }

    pub fn view(&self) -> View {
        let Some((_, take)) = self.0.last_key_value() else {
            return View::Hidden;
        };
        let notice = match take {
            Take::Recording { .. } => return View::Recording,
            Take::Transcribing => return View::Transcribing,
            Take::Pasting { .. } => return View::Pasting,
            Take::Ended(notice) => notice,
        };
        let (title, detail) = match notice {
            Notice::NoSpeech => (
                "No speech heard",
                "If you spoke, check the microphone in System Settings > Sound.",
            ),
            Notice::Unconfirmed { .. } => (
                "Paste not confirmed",
                "RYM cannot tell whether the text arrived.",
            ),
            Notice::NotPasted { reason, .. } => ("Not pasted", reason.as_str()),
            Notice::Failed { title, reason } => (*title, reason.as_str()),
        };
        View::Notice {
            title,
            detail: detail.into(),
            can_copy: notice.text().is_some(),
            brief: notice.is_brief(),
        }
    }

    /// How long the newest take has recorded, and its level.
    pub fn recording(&self) -> Option<(Instant, &Level)> {
        match self.0.last_key_value()?.1 {
            Take::Recording { since, level } => Some((*since, level)),
            _ => None,
        }
    }

    pub fn text(&self, take: TakeId) -> Option<&str> {
        match self.0.get(&take)? {
            Take::Ended(notice) => notice.text(),
            _ => None,
        }
    }

    pub fn dismiss(&mut self, take: TakeId) {
        if let Some(Take::Ended(_)) = self.0.get(&take) {
            self.0.remove(&take);
        }
    }

    /// Drops every brief notice, so that they do not appear one after the other.
    pub fn expire(&mut self) {
        self.0
            .retain(|_, take| !matches!(take, Take::Ended(notice) if notice.is_brief()));
    }
}

impl Notice {
    fn text(&self) -> Option<&str> {
        match self {
            Self::Unconfirmed { text } | Self::NotPasted { text, .. } => Some(text),
            Self::NoSpeech | Self::Failed { .. } => None,
        }
    }

    fn is_brief(&self) -> bool {
        matches!(self, Self::NoSpeech | Self::Unconfirmed { .. })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use anyhow::anyhow;
    use rym::mode::Mode;

    use super::*;

    const TIME: Duration = Duration::ZERO;

    fn recording(take: u64) -> Event {
        Event::Recording {
            take: TakeId(take),
            opened_in: TIME,
            level: Level::default(),
        }
    }

    fn transcribing(take: u64) -> Event {
        Event::Transcribing {
            take: TakeId(take),
            audio: TIME,
        }
    }

    fn transcribed(take: u64) -> Event {
        Event::Transcribed {
            take: TakeId(take),
            text: format!("text {take}"),
            mode: Mode::Plain,
            latency: TIME,
        }
    }

    fn delivered(take: u64, delivery: Delivery) -> Event {
        Event::Delivered {
            take: TakeId(take),
            delivery,
            latency: TIME,
        }
    }

    fn failed(take: u64, stage: Stage) -> Event {
        Event::Failed {
            take: TakeId(take),
            stage,
            error: anyhow!("unplugged"),
        }
    }

    const FOCUS_CHANGED: Delivery = Delivery::Skipped(Skipped::FocusChanged);

    fn after(events: impl IntoIterator<Item = Event>) -> Takes {
        let mut takes = Takes::default();
        for event in events {
            takes.on(&event);
        }
        takes
    }

    /// The view in a word, and the number of its take.
    fn shown(takes: &Takes) -> (&'static str, u64) {
        let view = match takes.view() {
            View::Hidden => return ("", 0),
            View::Recording => "recording",
            View::Transcribing => "transcribing",
            View::Pasting => "pasting",
            View::Notice { title, .. } => title,
        };
        (view, takes.newest().unwrap().0)
    }

    #[test]
    fn a_take_is_shown_from_its_start_to_its_confirmed_paste() {
        let mut takes = Takes::default();
        assert!(takes.recording().is_none());
        for (event, view) in [
            (recording(1), ("recording", 1)),
            (transcribing(1), ("transcribing", 1)),
            (transcribed(1), ("pasting", 1)),
            (delivered(1, Delivery::Confirmed), ("", 0)),
            (recording(2), ("recording", 2)),
            (Event::Cancelled { take: TakeId(2) }, ("", 0)),
        ] {
            takes.on(&event);
            assert_eq!(shown(&takes), view, "after {event:?}");
            assert_eq!(takes.recording().is_some(), view.0 == "recording");
        }
    }

    #[test]
    fn an_older_take_never_hides_a_newer_one() {
        for end in [
            delivered(1, Delivery::Confirmed),
            delivered(1, Delivery::Unconfirmed),
            delivered(1, FOCUS_CHANGED),
            failed(1, Stage::Transcription),
            failed(1, Stage::Delivery),
            Event::NoSpeech { take: TakeId(1) },
            Event::Cancelled { take: TakeId(1) },
        ] {
            let mut takes = after([recording(1), transcribing(1), recording(2)]);
            for event in [transcribed(1), end] {
                takes.on(&event);
                assert_eq!(shown(&takes), ("recording", 2), "after {event:?}");
            }
            takes.on(&transcribing(2));
            assert_eq!(shown(&takes), ("transcribing", 2));
        }
    }

    #[test]
    fn every_ending_but_a_confirmed_paste_is_explained() {
        for (end, title, text, brief) in [
            (
                delivered(1, Delivery::Unconfirmed),
                "Paste not confirmed",
                Some("text 1"),
                true,
            ),
            (
                delivered(1, FOCUS_CHANGED),
                "Not pasted",
                Some("text 1"),
                false,
            ),
            (
                failed(1, Stage::Delivery),
                "Not pasted",
                Some("text 1"),
                false,
            ),
            (
                failed(1, Stage::Transcription),
                "Could not transcribe",
                None,
                false,
            ),
            (failed(1, Stage::Capture), "Could not record", None, false),
            (
                Event::NoSpeech { take: TakeId(1) },
                "No speech heard",
                None,
                true,
            ),
        ] {
            let mut takes = after([recording(1), transcribing(1), transcribed(1), end]);
            assert_eq!(shown(&takes), (title, 1));
            assert_eq!(takes.text(TakeId(1)), text);
            let View::Notice {
                can_copy, brief: b, ..
            } = takes.view()
            else {
                panic!("no notice");
            };
            assert_eq!((can_copy, b), (text.is_some(), brief), "{title}");
            takes.dismiss(TakeId(1));
            assert_eq!(takes.view(), View::Hidden);
        }
    }

    #[test]
    fn a_new_recording_clears_all_but_text_that_was_not_pasted() {
        let skipped = [transcribed(1), delivered(1, FOCUS_CHANGED)];
        let unconfirmed = [transcribed(2), delivered(2, Delivery::Unconfirmed)];
        let mut takes = after(skipped.into_iter().chain(unconfirmed));
        takes.on(&failed(3, Stage::Capture));
        takes.on(&recording(4));
        takes.on(&Event::Cancelled { take: TakeId(4) });
        assert_eq!(shown(&takes), ("Not pasted", 1));
    }

    #[test]
    fn brief_notices_expire_together_and_the_others_stay() {
        let mut takes = after([
            transcribed(1),
            delivered(1, FOCUS_CHANGED),
            transcribed(2),
            delivered(2, Delivery::Unconfirmed),
            Event::NoSpeech { take: TakeId(3) },
        ]);
        assert_eq!(shown(&takes), ("No speech heard", 3));
        takes.expire();
        assert_eq!(shown(&takes), ("Not pasted", 1));
    }

    #[test]
    fn a_take_in_progress_cannot_be_dismissed() {
        let mut takes = after([recording(1)]);
        takes.dismiss(TakeId(1));
        assert_eq!(shown(&takes), ("recording", 1));
    }
}
