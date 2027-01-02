//! What the overlay has to say about each take.

use std::collections::BTreeMap;
use std::time::Instant;

use rym::audio::Level;
use rym::context::{Outcome, Place, Source, Summary, Unavailable};
use rym::engine::{Event, Stage, TakeId};
use rym::mode::{Mode, Service};
use rym::paste::{Delivery, Skipped};
use serde::Serialize;

/// Stands for a press before the engine could record it. The engine counts its takes from 1.
const NOT_READY: TakeId = TakeId(0);

/// The takes that still have something to show. The newest one is shown, so an older take can never
/// hide it. Only one that waits for its turn gives way to the formatting that it waits for, which the
/// user can cancel.
#[derive(Default)]
pub struct Takes(BTreeMap<TakeId, Take>);

enum Take {
    Recording {
        since: Instant,
        level: Level,
        mode: Mode,
        context: Summary,
        preview: Preview,
    },
    Transcribing {
        context: Summary,
    },
    /// The text is the transcript.
    Formatting {
        text: String,
        place: Place,
        context: Summary,
    },
    Pasting {
        text: String,
        /// There is nothing to apply the mode of the take, so the text is the transcript.
        unformatted: bool,
    },
    Ended(Notice),
}

enum Notice {
    NotReady,
    NoSpeech,
    /// The mode left out all that was said.
    OnlyFiller,
    Unformatted,
    /// The text has usually arrived, because many apps do not show their text to others.
    Unconfirmed {
        text: String,
        unformatted: bool,
    },
    NotPasted {
        title: &'static str,
        reason: String,
        text: String,
    },
    Failed {
        title: &'static str,
        reason: String,
    },
}

/// The words so far. They are nowhere but here, and go when the recording ends.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Preview {
    stable: String,
    /// It follows the stable text and can still change.
    provisional: String,
}

/// What the page draws.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum View {
    Hidden,
    /// `context` has a line for each source that the mode may read.
    Recording {
        context: Vec<&'static str>,
        preview: Preview,
    },
    Transcribing {
        context: Vec<&'static str>,
    },
    Formatting {
        /// Who gets the text, if it leaves this Mac.
        service: Option<Service>,
        context: Vec<&'static str>,
    },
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

const UNFORMATTED: &str = "The mode has no language model, so this is the plain transcript.";

/// After a transcript that was not pasted.
const RECOVERY: &str = "RYM pasted nothing. You can copy the plain transcript.";

impl Takes {
    pub fn on(&mut self, event: &Event) {
        self.withdraw_not_ready();
        match event {
            Event::Recording {
                take, mode, level, ..
            } => {
                // The user has moved on, so keep only what would otherwise be lost.
                self.0.retain(|_, take| match take {
                    Take::Ended(notice) => matches!(notice, Notice::NotPasted { .. }),
                    _ => true,
                });
                let since = Instant::now();
                let level = level.clone();
                let recording = Take::Recording {
                    since,
                    level,
                    mode: mode.clone(),
                    context: Summary::default(),
                    preview: Preview::default(),
                };
                self.0.insert(*take, recording);
            }
            Event::Context {
                take,
                source,
                outcome,
            } => {
                if let Some(Take::Recording { context, .. }) = self.0.get_mut(take) {
                    *context.get_mut(*source) = Some(*outcome);
                }
            }
            Event::Transcribing { take, .. } => {
                let context = match self.0.remove(take) {
                    Some(Take::Recording { context, .. }) => context,
                    _ => Summary::default(),
                };
                self.0.insert(*take, Take::Transcribing { context });
            }
            Event::Transcribed {
                take, text, mode, ..
            } => {
                let text = text.clone();
                let unformatted = *mode != Mode::Plain;
                self.0.insert(*take, Take::Pasting { text, unformatted });
            }
            Event::Formatting {
                take,
                place,
                context,
            } => {
                let (text, _) = self.take_text(*take);
                let (place, context) = (*place, *context);
                let formatting = Take::Formatting {
                    text,
                    place,
                    context,
                };
                self.0.insert(*take, formatting);
            }
            Event::Formatted { take, text, .. } => {
                let text = text.clone();
                let unformatted = false;
                self.0.insert(*take, Take::Pasting { text, unformatted });
            }
            Event::Cancelled { take } => {
                if let Some(Take::Formatting { text, .. }) = self.0.remove(take) {
                    let notice = Notice::NotPasted {
                        title: "Formatting cancelled",
                        reason: RECOVERY.into(),
                        text,
                    };
                    self.end(*take, notice);
                }
            }
            Event::NoSpeech { take } => {
                let notice = match self.0.get(take) {
                    Some(Take::Formatting { .. }) => Notice::OnlyFiller,
                    _ => Notice::NoSpeech,
                };
                self.end(*take, notice);
            }
            Event::Delivered { take, delivery, .. } => {
                let (text, unformatted) = self.take_text(*take);
                let not_pasted = |reason: &str| Notice::NotPasted {
                    title: "Not pasted",
                    reason: reason.into(),
                    text: text.clone(),
                };
                let notice = match delivery {
                    Delivery::Confirmed if unformatted => Notice::Unformatted,
                    Delivery::Confirmed => return,
                    Delivery::Skipped(Skipped::FocusChanged) => {
                        not_pasted("The focus moved before the text was ready.")
                    }
                    Delivery::Skipped(Skipped::SecureField) => {
                        not_pasted("RYM does not paste into password fields.")
                    }
                    Delivery::Skipped(Skipped::SelectionTruncated) => not_pasted(
                        "The selected text is too long, so this is only about its start. Pasting \
                         would replace all of it.",
                    ),
                    Delivery::Unconfirmed => Notice::Unconfirmed { text, unformatted },
                };
                self.end(*take, notice);
            }
            Event::Failed { take, stage, error } => {
                let reason = format!("{error:#}");
                let failed = |title, reason| Notice::Failed { title, reason };
                let notice = match stage {
                    Stage::Capture => failed("Could not record", reason),
                    Stage::Transcription => failed("Could not transcribe", reason),
                    Stage::Formatting => Notice::NotPasted {
                        title: "Could not format",
                        reason: format!("{reason} {RECOVERY}"),
                        text: self.take_text(*take).0,
                    },
                    Stage::Delivery => Notice::NotPasted {
                        title: "Not pasted",
                        reason,
                        text: self.take_text(*take).0,
                    },
                };
                self.end(*take, notice);
            }
            Event::Paused | Event::Resumed => {}
        }
    }

    pub fn not_ready(&mut self) {
        self.end(NOT_READY, Notice::NotReady);
    }

    pub fn withdraw_not_ready(&mut self) {
        self.0.remove(&NOT_READY);
    }

    /// Late text of a take that has stopped is of no use.
    pub fn preview(&mut self, take: TakeId, stable: &str, provisional: String) {
        if let Some(Take::Recording { preview, .. }) = self.0.get_mut(&take) {
            *preview = Preview {
                stable: stable.into(),
                provisional,
            };
        }
    }

    fn end(&mut self, take: TakeId, notice: Notice) {
        self.0.insert(take, Take::Ended(notice));
    }

    /// The text, and whether it lacks its formatting.
    fn take_text(&mut self, take: TakeId) -> (String, bool) {
        match self.0.remove(&take) {
            Some(Take::Pasting { text, unformatted }) => (text, unformatted),
            Some(Take::Formatting { text, .. }) => (text, true),
            _ => (String::new(), false),
        }
    }

    fn current(&self) -> Option<(&TakeId, &Take)> {
        if let Some(not_ready) = self.0.get_key_value(&NOT_READY) {
            return Some(not_ready);
        }
        let newest = self.0.last_key_value()?;
        let mut takes = self.0.iter();
        match newest.1 {
            Take::Transcribing { .. } => takes
                .find(|(_, take)| matches!(take, Take::Formatting { .. }))
                .or(Some(newest)),
            _ => Some(newest),
        }
    }

    /// The take of the view.
    pub fn shown(&self) -> Option<TakeId> {
        Some(*self.current()?.0)
    }

    pub fn view(&self) -> View {
        let Some((_, take)) = self.current() else {
            return View::Hidden;
        };
        let notice = match take {
            Take::Recording {
                context, preview, ..
            } => {
                let (context, preview) = (describe(*context), preview.clone());
                return View::Recording { context, preview };
            }
            Take::Transcribing { context } => {
                let context = describe(*context);
                return View::Transcribing { context };
            }
            Take::Formatting { place, context, .. } => {
                let service = match place {
                    Place::Local => None,
                    Place::Remote(service) => Some(*service),
                };
                let context = describe(*context);
                return View::Formatting { service, context };
            }
            Take::Pasting { .. } => return View::Pasting,
            Take::Ended(notice) => notice,
        };
        let (title, detail) = match notice {
            Notice::NotReady => (
                "RYM was not ready",
                "It was still starting, so it recorded nothing. Try again in a moment.",
            ),
            Notice::NoSpeech => (
                "No speech heard",
                if cfg!(target_os = "macos") {
                    "If you spoke, check the microphone in System Settings > Sound."
                } else {
                    "If you spoke, check the microphone in the sound settings."
                },
            ),
            Notice::OnlyFiller => (
                "Nothing to paste",
                "The mode found only filler words. Copy Last Transcript in the menu still has them.",
            ),
            Notice::Unformatted => ("Pasted without the mode", UNFORMATTED),
            Notice::Unconfirmed {
                unformatted: true, ..
            } => ("Paste not confirmed", UNFORMATTED),
            Notice::Unconfirmed { .. } => (
                "Paste not confirmed",
                "RYM cannot tell whether the text arrived.",
            ),
            Notice::NotPasted { title, reason, .. } => (*title, reason.as_str()),
            Notice::Failed { title, reason } => (*title, reason.as_str()),
        };
        View::Notice {
            title,
            detail: detail.into(),
            can_copy: notice.text().is_some(),
            brief: notice.is_brief(),
        }
    }

    /// When the newest take began to record, its level and its mode.
    pub fn recording(&self) -> Option<(Instant, &Level, &Mode)> {
        match self.0.last_key_value()?.1 {
            Take::Recording {
                since, level, mode, ..
            } => Some((*since, level, mode)),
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

fn describe(context: Summary) -> Vec<&'static str> {
    use Outcome::{Truncated, Whole};
    let lines = context.map(|source, outcome| {
        let line = match (source, outcome?) {
            (Source::SelectedText, Whole) => "Uses the selected text",
            (Source::SelectedText, Truncated) => "Selected text too long: uses only its start",
            (Source::SelectedText, Outcome::Unavailable(reason)) => match reason {
                Unavailable::Empty | Unavailable::NotText => "No text is selected",
                Unavailable::Protected => "Does not read a password field",
                Unavailable::NoAnswer => "This app does not say what is selected",
            },
            (Source::Clipboard, Whole) => "Uses the clipboard",
            (Source::Clipboard, Truncated) => "Clipboard too long: uses only its start",
            (Source::Clipboard, Outcome::Unavailable(reason)) => match reason {
                Unavailable::Empty => "The clipboard is empty",
                Unavailable::NotText => "The clipboard has no text",
                Unavailable::Protected => "The clipboard is private, so RYM does not read it",
                Unavailable::NoAnswer => "The clipboard does not respond",
            },
        };
        Some(line)
    });
    [lines.selected_text, lines.clipboard]
        .into_iter()
        .flatten()
        .collect()
}

impl Notice {
    fn text(&self) -> Option<&str> {
        match self {
            Self::Unconfirmed { text, .. } | Self::NotPasted { text, .. } => Some(text),
            Self::NotReady
            | Self::NoSpeech
            | Self::OnlyFiller
            | Self::Unformatted
            | Self::Failed { .. } => None,
        }
    }

    fn is_brief(&self) -> bool {
        matches!(
            self,
            Self::NotReady
                | Self::NoSpeech
                | Self::OnlyFiller
                | Self::Unformatted
                | Self::Unconfirmed { .. }
        )
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use anyhow::anyhow;
    use rym::audio::Sound;
    use rym::mode::CustomMode;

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

    fn transcribed(take: u64) -> Event {
        Event::Transcribed {
            take: TakeId(take),
            text: format!("text {take}"),
            heard: format!("heard {take}"),
            mode: Mode::Plain,
            latency: TIME,
        }
    }

    /// Transcribed in a mode of the user.
    fn custom(take: u64) -> Event {
        Event::Transcribed {
            take: TakeId(take),
            text: format!("text {take}"),
            heard: format!("heard {take}"),
            mode: Mode::Custom(CustomMode {
                id: "1".into(),
                name: "Email".into(),
                prompt: String::new(),
                examples: Vec::new(),
                context: Default::default(),
                model: Default::default(),
            }),
            latency: TIME,
        }
    }

    fn formatting(take: u64) -> Event {
        Event::Formatting {
            take: TakeId(take),
            place: Place::Local,
            context: Summary::default(),
        }
    }

    fn formatted(take: u64) -> Event {
        Event::Formatted {
            take: TakeId(take),
            text: format!("formatted {take}"),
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
            View::Recording { .. } => "recording",
            View::Transcribing { .. } => "transcribing",
            View::Formatting { .. } => "formatting",
            View::Pasting => "pasting",
            View::Notice { title, .. } => title,
        };
        (view, takes.shown().unwrap().0)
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
            (custom(3), ("pasting", 3)),
            (formatting(3), ("formatting", 3)),
            (formatted(3), ("pasting", 3)),
            (delivered(3, Delivery::Confirmed), ("", 0)),
        ] {
            takes.on(&event);
            assert_eq!(shown(&takes), view, "after {event:?}");
            assert_eq!(takes.recording().is_some(), view.0 == "recording");
        }
    }

    #[test]
    fn what_a_mode_read_is_in_view_until_the_paste() {
        let context = Summary {
            selected_text: Some(Outcome::Truncated),
            clipboard: Some(Outcome::Unavailable(Unavailable::NotText)),
        };
        let lines = vec![
            "Selected text too long: uses only its start",
            "The clipboard has no text",
        ];
        let take = TakeId(1);
        let read = |source, outcome| Event::Context {
            take,
            source,
            outcome,
        };
        let mut takes = after([
            recording(1),
            read(Source::Clipboard, context.clipboard.unwrap()),
            read(Source::SelectedText, context.selected_text.unwrap()),
        ]);
        let context_of = |takes: &Takes| match takes.view() {
            View::Recording { context, .. }
            | View::Transcribing { context }
            | View::Formatting { context, .. } => context,
            view => panic!("{view:?}"),
        };
        assert_eq!(context_of(&takes), lines);
        takes.on(&transcribing(1));
        assert_eq!(context_of(&takes), lines);
        takes.on(&custom(1));
        let remote = Service::ALL.map(|service| (Place::Remote(service), Some(service)));
        for (place, expected) in [(Place::Local, None)].into_iter().chain(remote) {
            takes.on(&custom(1));
            takes.on(&Event::Formatting {
                take,
                place,
                context,
            });
            assert_eq!(context_of(&takes), lines);
            assert!(
                matches!(takes.view(), View::Formatting { service, .. } if service == expected)
            );
        }
        // The next take starts without it.
        takes.on(&recording(2));
        assert_eq!(context_of(&takes), Vec::<&str>::new());

        let too_long = Delivery::Skipped(Skipped::SelectionTruncated);
        let takes = after([
            custom(1),
            formatting(1),
            formatted(1),
            delivered(1, too_long),
        ]);
        assert_eq!(shown(&takes), ("Not pasted", 1));
        assert_eq!(takes.text(take), Some("formatted 1"));
    }

    #[test]
    fn a_preview_shows_only_while_its_take_records() {
        let mut takes = after([recording(1)]);
        let text = |takes: &Takes| match takes.view() {
            View::Recording { preview, .. } => Some((preview.stable, preview.provisional)),
            _ => None,
        };
        takes.preview(TakeId(1), "One.", "Two".into());
        assert_eq!(text(&takes), Some(("One.".into(), "Two".into())));
        takes.on(&transcribing(1));
        takes.preview(TakeId(1), "One.", "Two three".into());
        assert_eq!(takes.view(), View::Transcribing { context: vec![] });
        assert_eq!(takes.text(TakeId(1)), None);

        // The reading of an earlier take can end late.
        takes.on(&recording(2));
        takes.preview(TakeId(1), "One.", "Two three".into());
        assert_eq!(text(&takes), Some(Default::default()));
        takes.preview(TakeId(2), "", "Four".into());
        takes.on(&Event::Cancelled { take: TakeId(2) });
        takes.preview(TakeId(2), "", "Four".into());
        assert_eq!(shown(&takes), ("transcribing", 1));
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
    fn a_take_that_waits_does_not_hide_the_formatting_before_it() {
        let mut takes = after([custom(1), formatting(1)]);
        for (event, view) in [
            (recording(2), ("recording", 2)),
            (transcribing(2), ("formatting", 1)),
            (failed(1, Stage::Formatting), ("transcribing", 2)),
        ] {
            takes.on(&event);
            assert_eq!(shown(&takes), view, "after {event:?}");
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
    fn a_take_without_its_formatting_offers_the_transcript_and_a_formatted_one_its_text() {
        let cancelled = || Event::Cancelled { take: TakeId(1) };
        for (events, title, text, brief) in [
            (
                vec![formatting(1), cancelled()],
                "Formatting cancelled",
                Some("text 1"),
                false,
            ),
            (
                vec![formatting(1), failed(1, Stage::Formatting)],
                "Could not format",
                Some("text 1"),
                false,
            ),
            (
                vec![formatting(1), Event::NoSpeech { take: TakeId(1) }],
                "Nothing to paste",
                None,
                true,
            ),
            (
                vec![failed(1, Stage::Formatting)],
                "Could not format",
                Some("text 1"),
                false,
            ),
            (
                vec![formatting(1), formatted(1), delivered(1, FOCUS_CHANGED)],
                "Not pasted",
                Some("formatted 1"),
                false,
            ),
            (
                vec![delivered(1, Delivery::Confirmed)],
                "Pasted without the mode",
                None,
                true,
            ),
            (
                vec![delivered(1, Delivery::Unconfirmed)],
                "Paste not confirmed",
                Some("text 1"),
                true,
            ),
        ] {
            let mut takes = after([custom(1)].into_iter().chain(events));
            assert_eq!(shown(&takes), (title, 1));
            assert_eq!(takes.text(TakeId(1)), text, "{title}");
            // The next recording must not take away a text that is nowhere else.
            takes.on(&recording(2));
            takes.on(&Event::Cancelled { take: TakeId(2) });
            assert_eq!(takes.view() == View::Hidden, brief, "{title}");
        }
        // The app quits before the paste.
        assert_eq!(after([custom(1), cancelled()]).view(), View::Hidden);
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
    fn a_press_before_the_engine_runs_is_explained_for_a_moment() {
        let mut takes = Takes::default();
        for end in [Takes::expire, Takes::withdraw_not_ready, |takes: &mut _| {
            Takes::dismiss(takes, takes.shown().unwrap())
        }] {
            takes.not_ready();
            let View::Notice {
                title,
                can_copy,
                brief,
                ..
            } = takes.view()
            else {
                panic!("no notice");
            };
            assert_eq!((title, can_copy, brief), ("RYM was not ready", false, true));
            assert!(takes.recording().is_none());
            end(&mut takes);
            assert_eq!(takes.view(), View::Hidden);
        }
    }

    #[test]
    fn a_press_before_the_engine_runs_gives_way_to_what_the_engine_does() {
        for (event, view) in [
            (recording(1), "recording"),
            (failed(1, Stage::Capture), "Could not record"),
        ] {
            let mut takes = Takes::default();
            takes.not_ready();
            takes.on(&event);
            assert_eq!(shown(&takes), (view, 1));
            takes.on(&Event::Cancelled { take: TakeId(1) });
            takes.dismiss(TakeId(1));
            assert_eq!(takes.view(), View::Hidden);
        }
    }

    #[test]
    fn a_press_before_the_engine_runs_keeps_a_text_that_was_not_pasted() {
        let mut takes = after([transcribed(1), delivered(1, FOCUS_CHANGED)]);
        takes.not_ready();
        assert_eq!(shown(&takes), ("RYM was not ready", 0));
        takes.expire();
        assert_eq!(shown(&takes), ("Not pasted", 1));
        assert_eq!(takes.text(TakeId(1)), Some("text 1"));
    }

    #[test]
    fn a_take_in_progress_cannot_be_dismissed() {
        let mut takes = after([recording(1)]);
        takes.dismiss(TakeId(1));
        assert_eq!(shown(&takes), ("recording", 1));
    }
}
