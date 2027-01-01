//! Who speaks when in a recording, and which parts of its transcript are from whom.
//!
//! [`find`] hears a saved meeting, [`Found`] keeps the result with it, [`edit`] keeps what the user
//! corrects, and [`labels`] gives the transcript with both. They use [`Analyzer`], which finds the
//! speakers in any audio, and [`Analysis::label`]. `docs/speakers.md` has the measurements behind this.

mod edits;
mod gguf;
mod listener;
mod math;
mod meeting;
mod mel;
mod network;
mod turns;

use std::cmp::Reverse;
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::time::Duration;

use anyhow::Result;
use serde::{Deserialize, Serialize};

pub use edits::{Edits, Person};
pub use meeting::{Edit, Found, Labels, edit, find, labels, names};
pub use network::Network;

use crate::archive::SegmentId;
use crate::meeting::Track;
use listener::Listener;
use network::Activity;
use turns::Turns;

/// Means the same person in every analysis of one meeting, see [`Analysis::keep_speakers`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SpeakerId(pub u32);

impl fmt::Display for SpeakerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Speaker {}", self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Place {
    /// At this Mac: only the microphone hears them. That is usually the user, but nobody knows.
    Here,
    /// In what this Mac plays, such as a call. The microphone may hear their echo.
    There,
}

impl From<Track> for Place {
    fn from(track: Track) -> Self {
        match track {
            Track::Microphone => Self::Here,
            Track::System => Self::There,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Speaker {
    pub id: SpeakerId,
    pub place: Place,
}

/// One speaker talks, with short pauses at most. Turns of different speakers can overlap.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub start: Duration,
    pub end: Duration,
    pub speaker: SpeakerId,
    /// How sure the network is that it hears this speaker, from 0 to 1.
    pub certainty: f32,
}

/// All that one run finds. To store it, use serde.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Analysis {
    /// In the order in which they start to speak.
    pub speakers: Vec<Speaker>,
    /// In the order of their start.
    pub turns: Vec<Turn>,
}

/// Where a segment of the transcript is in the recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub segment: SegmentId,
    /// The track of its text.
    pub place: Place,
    pub start: Duration,
    pub end: Duration,
}

/// From whom a segment is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Label {
    /// Who speaks most of it. None if the analysis heard nobody.
    pub speaker: Option<SpeakerId>,
    /// From 0 to 1. Below [`Label::SURE`], show that it is a guess.
    pub certainty: f32,
    /// Who else speaks in it, at the same time or before or after.
    pub others: Vec<SpeakerId>,
    /// The microphone probably only heard the loudspeakers, so the other track has the same text.
    pub echo: bool,
    /// The user assigned the segment.
    pub by_user: bool,
}

impl Label {
    pub const SURE: f32 = 0.7;

    pub fn is_sure(&self) -> bool {
        self.speaker.is_some() && self.certainty >= Self::SURE
    }
}

/// Finds the speakers of a recording of any length. It keeps about 30 s of sound in a form for the
/// network, and the turns so far.
pub struct Analyzer<'a> {
    listener: Listener<'a>,
    turns: Turns,
    /// The power of the tracks in the frames that the listener did not return yet.
    microphone: Power,
    system: Power,
}

impl<'a> Analyzer<'a> {
    pub fn new(network: &'a Network) -> Result<Self> {
        Ok(Self {
            listener: Listener::new(network)?,
            turns: Turns::default(),
            microphone: Power::default(),
            system: Power::default(),
        })
    }

    /// Adds the next samples of both tracks, mono at 16 kHz and from the same time. A track that has
    /// no sound then is silent, with zeros. Returns after the network has heard them, so any length
    /// is possible, and a short one can be stopped soon.
    ///
    /// # Panics
    ///
    /// If one is longer.
    pub fn feed(&mut self, microphone: &[f32], system: &[f32]) {
        assert_eq!(
            microphone.len(),
            system.len(),
            "the tracks have the same length"
        );
        const PIECE: usize = 16_000;
        for (microphone, system) in microphone.chunks(PIECE).zip(system.chunks(PIECE)) {
            // Together, an echo is the same voice at the same time, not one more speaker.
            let both: Vec<f32> = microphone.iter().zip(system).map(|(a, b)| a + b).collect();
            self.microphone.feed(microphone);
            self.system.feed(system);
            let heard = self.listener.feed(&both);
            self.add(&heard);
        }
    }

    fn add(&mut self, heard: &[Activity]) {
        for activity in heard {
            let [microphone, system] = [&mut self.microphone, &mut self.system].map(Power::next);
            self.turns.add(activity, microphone, system);
        }
    }

    /// The speakers get the numbers from 1.
    pub fn finish(self) -> Analysis {
        self.finish_while(&mut || true).unwrap_or_default()
    }

    /// The same, but asks `go_on` before each part of the rest, and stops with `None` if it says no.
    pub fn finish_while(mut self, go_on: &mut dyn FnMut() -> bool) -> Option<Analysis> {
        let heard = self.listener.finish(go_on)?;
        self.add(&heard);
        Some(self.turns.finish())
    }
}

/// The power of a track in each frame.
#[derive(Default)]
struct Power {
    /// The samples of an unfinished frame.
    rest: Vec<f32>,
    frames: VecDeque<f32>,
}

impl Power {
    fn feed(&mut self, samples: &[f32]) {
        self.rest.extend_from_slice(samples);
        let (frames, rest) = self.rest.as_chunks::<{ mel::STEP }>();
        let power = |frame: &[f32; mel::STEP]| frame.iter().map(|s| s * s).sum::<f32>();
        self.frames
            .extend(frames.iter().map(|frame| power(frame) / mel::STEP as f32));
        self.rest = rest.to_vec();
    }

    fn next(&mut self) -> f32 {
        self.frames.pop_front().unwrap_or(0.0)
    }
}

/// A shorter part of a segment says nothing about it.
const LEAST: Duration = Duration::from_millis(200);

impl Analysis {
    /// Gives the speakers the numbers that they had in the analysis before, which the edits use. Both
    /// are of the same recording, but one may have more of it. New speakers get new numbers. So does
    /// one who is now in the other place: two people who talk at the same time must not swap names.
    ///
    /// `missed` are those whom only earlier analyses found. They come after everybody from `before`,
    /// because their turns can be from a time when less was known.
    pub fn keep_speakers(&mut self, before: &Analysis, missed: &Analysis, edits: &Edits) {
        let mut shared = Vec::new();
        let last = before.speakers.iter().map(|old| (before, old));
        let earlier = missed.speakers.iter().map(|old| (missed, old));
        let all: Vec<_> = last.chain(earlier).collect();
        for new in &self.speakers {
            for (index, (from, old)) in all.iter().enumerate() {
                if old.place != new.place {
                    continue;
                }
                let (new_turns, old_turns) = (self.turns_of(new.id), from.turns_of(old.id));
                let time = |turns: &[Turn]| turns.iter().map(|turn| turn.end - turn.start).sum();
                let (new_time, old_time): (Duration, Duration) =
                    (time(&new_turns), time(&old_turns));
                let both = new_turns.iter().flat_map(|new| {
                    let old_turns = old_turns.iter();
                    old_turns.map(|old| overlap(new, (old.start, old.end)))
                });
                let both: Duration = both.sum();
                // The rest of the recording may be in only one of them, so the shorter time counts.
                if both > new_time.min(old_time) / 2 {
                    let is_missed = index >= before.speakers.len();
                    shared.push((is_missed, both, new.id, old.id));
                }
            }
        }
        shared.sort_by_key(|(is_missed, both, new, old)| (*is_missed, Reverse(*both), *new, *old));
        let mut ids = BTreeMap::new();
        for (_, _, new, old) in shared {
            if !ids.contains_key(&new) && !ids.values().any(|id| *id == old) {
                ids.insert(new, old);
            }
        }
        let mut unused = edits.unused(before).max(edits.unused(missed));
        for speaker in &mut self.speakers {
            speaker.id = *ids.entry(speaker.id).or_insert_with(|| {
                let id = unused;
                unused.0 += 1;
                id
            });
        }
        self.turns
            .iter_mut()
            .for_each(|turn| turn.speaker = ids[&turn.speaker]);
    }

    fn turns_of(&self, speaker: SpeakerId) -> Vec<Turn> {
        let turns = self.turns.iter().copied();
        turns.filter(|turn| turn.speaker == speaker).collect()
    }

    /// From whom a segment is, with what the user corrected.
    pub fn label(&self, span: Span, edits: &Edits) -> Label {
        // The time of each person who can be heard on this track, and that weighted by certainty.
        let mut heard: BTreeMap<SpeakerId, (Duration, f32)> = BTreeMap::new();
        let mut elsewhere = Duration::ZERO;
        for turn in &self.turns {
            let time = overlap(turn, (span.start, span.end));
            let speaker = self
                .speakers
                .iter()
                .find(|speaker| speaker.id == turn.speaker);
            if time.is_zero() {
                continue;
            } else if speaker.is_some_and(|speaker| speaker.place != span.place) {
                elsewhere += time;
            } else {
                let person = heard.entry(edits.resolve(turn.speaker)).or_default();
                person.0 += time;
                person.1 += time.as_secs_f32() * turn.certainty;
            }
        }
        heard.retain(|_, (time, _)| *time >= LEAST);
        let mut people: Vec<_> = heard.into_iter().collect();
        people.sort_by_key(|(id, (time, _))| (Reverse(*time), *id));

        let length = span.end.saturating_sub(span.start);
        let mut label = Label {
            others: people.iter().skip(1).map(|(id, _)| *id).collect(),
            ..Label::default()
        };
        if let Some((speaker, (_, sure))) = people.first() {
            let all: Duration = people.iter().map(|(_, (time, _))| *time).sum();
            // With words where hardly anybody was heard, one of both is wrong.
            let known = all.max(length / 2).as_secs_f32();
            label.speaker = Some(*speaker);
            label.certainty = (sure / known).min(1.0);
        } else {
            label.echo = span.place == Place::Here && elsewhere >= LEAST.max(length / 2);
        }
        if let Some(speaker) = edits.assigned(span.segment) {
            label.others.extend(label.speaker);
            label.others.retain(|other| *other != speaker);
            label.others.sort();
            label.speaker = Some(speaker);
            label.certainty = 1.0;
            label.echo = false;
            label.by_user = true;
        }
        label
    }
}

fn overlap(turn: &Turn, (start, end): (Duration, Duration)) -> Duration {
    turn.end.min(end).saturating_sub(turn.start.max(start))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Place::{Here, There};

    const ONE: SpeakerId = SpeakerId(1);
    const TWO: SpeakerId = SpeakerId(2);
    const THREE: SpeakerId = SpeakerId(3);

    /// The turns are from second to second.
    fn analysis(speakers: &[(SpeakerId, Place)], turns: &[(SpeakerId, u64, u64)]) -> Analysis {
        let speakers = speakers.iter().map(|&(id, place)| Speaker { id, place });
        let turns = turns.iter().map(|&(speaker, start, end)| Turn {
            start: Duration::from_secs(start),
            end: Duration::from_secs(end),
            speaker,
            certainty: 0.9,
        });
        Analysis {
            speakers: speakers.collect(),
            turns: turns.collect(),
        }
    }

    fn span(place: Place, start: u64, end: u64) -> Span {
        Span {
            segment: SegmentId(start),
            place,
            start: Duration::from_secs(start),
            end: Duration::from_secs(end),
        }
    }

    #[test]
    fn each_track_has_its_own_speakers() {
        let call = analysis(&[(ONE, There), (TWO, Here)], &[(ONE, 0, 10), (TWO, 8, 20)]);
        let label = |place, start, end| call.label(span(place, start, end), &Edits::default());
        let there = label(There, 5, 10);
        assert_eq!(
            (there.speaker, there.is_sure(), there.others.len()),
            (Some(ONE), true, 0)
        );
        let here = label(Here, 8, 12);
        assert_eq!(
            (here.speaker, here.is_sure(), here.others.len()),
            (Some(TWO), true, 0)
        );
        // The microphone hears the loudspeakers.
        assert_eq!(
            label(Here, 1, 6),
            Label {
                echo: true,
                ..Label::default()
            }
        );
        // Nobody is in the call then, so nobody gets the text.
        assert_eq!(label(There, 12, 15), Label::default());
        assert_eq!(label(Here, 30, 31), Label::default());
    }

    #[test]
    fn two_speakers_in_one_segment_make_it_unsure() {
        let both = analysis(&[(ONE, There), (TWO, There)], &[(ONE, 0, 10), (TWO, 6, 12)]);
        let label = |start, end| both.label(span(There, start, end), &Edits::default());
        let overlap = label(6, 10);
        assert_eq!((overlap.speaker, overlap.is_sure()), (Some(ONE), false));
        assert_eq!(overlap.others, [TWO]);
        let one_after_the_other = label(8, 12);
        assert_eq!(
            (one_after_the_other.speaker, one_after_the_other.is_sure()),
            (Some(TWO), false)
        );
        // Most of these words are from somebody whom the analysis did not hear.
        let hardly = label(11, 21);
        assert_eq!((hardly.speaker, hardly.is_sure()), (Some(TWO), false));
    }

    #[test]
    fn edits_win_over_every_analysis() {
        let before = analysis(
            &[(ONE, There), (TWO, There)],
            &[(ONE, 0, 10), (TWO, 10, 20)],
        );
        let mut edits = Edits::default();
        edits.rename(TWO, "Anna");
        edits.assign(SegmentId(3), TWO);

        // The next run hears more, finds one more person first, and numbers them from 1 again.
        let speakers = [(ONE, There), (TWO, There), (THREE, There)];
        let turns = [(ONE, 0, 2), (TWO, 2, 10), (THREE, 10, 19), (ONE, 20, 60)];
        let mut after = analysis(&speakers, &turns);
        after.keep_speakers(&before, &Analysis::default(), &edits);
        let ids: Vec<u32> = after.turns.iter().map(|turn| turn.speaker.0).collect();
        assert_eq!(ids, [3, 1, 2, 3]);
        assert_eq!(edits.name(after.turns[2].speaker), Some("Anna"));

        let label = after.label(span(There, 3, 6), &edits);
        assert_eq!(
            (label.speaker, label.by_user, label.is_sure()),
            (Some(TWO), true, true)
        );
        assert_eq!(label.others, [ONE]);
        // Even if nobody is left.
        let label = Analysis::default().label(span(There, 3, 6), &edits);
        assert_eq!((label.speaker, label.by_user), (Some(TWO), true));

        edits.release(SegmentId(3));
        edits.merge(ONE, TWO);
        let label = after.label(span(There, 5, 15), &edits);
        assert_eq!(
            (label.speaker, label.is_sure(), label.others.len()),
            (Some(TWO), true, 0)
        );
    }

    #[test]
    fn the_same_analysis_keeps_all_numbers() {
        let before = analysis(
            &[(THREE, There), (ONE, Here)],
            &[(THREE, 0, 5), (ONE, 4, 9)],
        );
        let mut after = analysis(&[(ONE, There), (TWO, Here)], &[(ONE, 0, 5), (TWO, 4, 9)]);
        after.keep_speakers(&before, &Analysis::default(), &Edits::default());
        assert_eq!(after, before);
    }

    #[test]
    fn two_people_who_talk_at_the_same_time_keep_their_names() {
        let turns = [(ONE, 0, 10), (TWO, 0, 10), (ONE, 20, 24), (TWO, 30, 34)];
        let before = analysis(&[(ONE, There), (TWO, Here)], &turns);
        // The other way round, and only the time together is found again.
        let mut after = analysis(&[(ONE, Here), (TWO, There)], &turns[..2]);
        after.keep_speakers(&before, &Analysis::default(), &Edits::default());
        assert_eq!(
            after.speakers.iter().map(|s| s.id).collect::<Vec<_>>(),
            [TWO, ONE]
        );
    }

    #[test]
    fn a_short_shared_time_is_not_the_same_speaker() {
        let before = analysis(&[(ONE, There)], &[(ONE, 0, 10)]);
        let mut after = analysis(&[(ONE, There)], &[(ONE, 9, 20)]);
        after.keep_speakers(&before, &Analysis::default(), &Edits::default());
        assert_eq!(after.speakers[0].id, TWO);
    }

    #[test]
    fn who_was_missed_takes_no_number_from_the_last_analysis() {
        let before = analysis(&[(ONE, There)], &[(ONE, 0, 4)]);
        let missed = analysis(&[(TWO, There)], &[(TWO, 3, 14)]);
        // Most of the first one is where the other one was once.
        let mut after = analysis(
            &[(TWO, There), (ONE, There)],
            &[(TWO, 0, 10), (ONE, 10, 14)],
        );
        after.keep_speakers(&before, &missed, &Edits::default());
        let ids: Vec<_> = after.turns.iter().map(|turn| turn.speaker).collect();
        assert_eq!(ids, [ONE, TWO]);
    }

    #[test]
    fn an_analysis_can_be_stored() {
        let stored = analysis(&[(ONE, There)], &[(ONE, 0, 10)]);
        let json = serde_json::to_string(&stored).unwrap();
        assert_eq!(serde_json::from_str::<Analysis>(&json).unwrap(), stored);
    }
}
