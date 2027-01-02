//! A saved meeting for somebody who reads it: its title, what its transcript lacks, a search, its
//! sound from any time on, and a copy as text.

mod text;

use std::collections::BTreeSet;
use std::fmt;
use std::time::Duration;

use anyhow::Result;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

pub use self::text::{Format, Style, Text, text, times};
pub(crate) use self::text::{MARKDOWN, clock, leave_out_echoes};
use crate::archive::{Archive, Content, Gap, MeetingId, Record, Segment, SegmentId, State, Tape};
use crate::audio::Clip;
use crate::meeting::Track;
use crate::platform::files;
use crate::speakers;

const TITLE: &str = "title";

/// What the user calls the meeting, or its [`default_title`].
pub fn title(record: &Record) -> Result<String> {
    let title = record.note::<Option<String>>(TITLE)?.flatten();
    Ok(title.unwrap_or_else(|| default_title(record.id())))
}

/// An empty title gives the default one back.
pub fn rename(record: &Record, title: &str) -> Result<()> {
    let title = one_line(title);
    record.set_note(TITLE, &Some(title).filter(|title| !title.is_empty()))
}

/// Such as "Thursday evening meeting", in the time zone of this Mac.
pub fn default_title(id: MeetingId) -> String {
    let time = local_time(id);
    let days = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    let part = match time.hour {
        5..12 => "morning",
        12..17 => "afternoon",
        17..22 => "evening",
        _ => "night",
    };
    format!("{} {part} meeting", days[time.weekday % 7])
}

/// A time as the clock on the wall shows it.
pub(crate) struct LocalTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    /// 0 is Sunday.
    pub weekday: usize,
    pub hour: u32,
    pub minute: u32,
}

fn local_time(id: MeetingId) -> LocalTime {
    files::local_time(id.0 / 1000)
}

/// Something that the transcript lacks, with its place. As text, it is a sentence for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub start: Duration,
    pub end: Duration,
    pub reason: Reason,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reason {
    /// There is no sound, for this reason. A pause is there once, for the time without either track.
    Gap(Track, Gap),
    /// There is sound that RYM could not transcribe, and why.
    Missing(Track, String),
    /// From here on, not all is transcribed yet.
    Unfinished,
}

impl fmt::Display for Note {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let source = |track: &Track| match track {
            Track::Microphone => "the microphone",
            Track::System => concat!("the sound of ", computer!()),
        };
        let time = spoken(self.end.saturating_sub(self.start));
        match &self.reason {
            Reason::Gap(_, Gap::Paused) => write!(f, "Paused for {time}."),
            Reason::Gap(track, Gap::Muted) => write!(f, "Muted {} for {time}.", source(track)),
            Reason::Gap(track, Gap::InputChanged) => {
                write!(f, "Changed {}, which took {time}.", source(track))
            }
            Reason::Gap(track, Gap::Lost(why)) => {
                let why = sentence(why);
                write!(f, "Lost {} for {time}: {why}.", source(track))
            }
            Reason::Gap(track, Gap::Dropped) => {
                let source = source(track);
                write!(
                    f,
                    "Lost {time} of {source}, probably because {} was too busy.",
                    computer!()
                )
            }
            Reason::Missing(track, why) => {
                let (source, why) = (source(track), sentence(why));
                write!(f, "Could not transcribe {time} of {source}: {why}.")
            }
            Reason::Unfinished => write!(f, "The transcript is not finished from here on."),
        }
    }
}

/// The reason of an error, to end with a period of ours.
fn sentence(why: &str) -> String {
    one_line(why).trim_end_matches('.').into()
}

fn spoken(time: Duration) -> String {
    match time.as_secs() {
        0 => "less than a second".into(),
        seconds @ 1..60 => format!("{seconds} s"),
        seconds @ 60..3600 => format!("{} min {} s", seconds / 60, seconds % 60),
        seconds => format!("{} h {} min", seconds / 3600, seconds / 60 % 60),
    }
}

/// Everything that is not in the transcript, in the order of its start.
pub fn notes(record: &Record) -> Result<Vec<Note>> {
    // What fails while this reads is then either missing or not finished.
    let meeting = record.meeting()?;
    let mut notes: Vec<Note> = Vec::new();
    let mut pauses: Vec<Note> = Vec::new();
    for track in record.tracks()? {
        let mut paused = Vec::new();
        for part in record.parts(track)? {
            let Content::Gap(gap) = part.content else {
                continue;
            };
            let list = if gap == Gap::Paused {
                &mut paused
            } else {
                &mut notes
            };
            list.push(Note {
                start: part.start,
                end: part.end,
                reason: Reason::Gap(track, gap),
            });
        }
        pauses = shared(pauses, paused);
    }
    notes.extend(pauses);
    notes.extend(record.missing()?.into_iter().map(|missing| Note {
        start: missing.start,
        end: missing.end,
        reason: Reason::Missing(missing.track, missing.why),
    }));
    if meeting.state != State::Done && meeting.settled < meeting.length {
        notes.push(Note {
            start: meeting.settled,
            end: meeting.length,
            reason: Reason::Unfinished,
        });
    }
    notes.sort_by_key(|note| note.start);
    Ok(notes)
}

/// The pauses of two tracks: what they have in common, and any that only one of them has.
fn shared(one: Vec<Note>, other: Vec<Note>) -> Vec<Note> {
    let overlap = |a: &Note, b: &Note| a.start < b.end && b.start < a.end;
    let common = one.iter().flat_map(|a| {
        let same = other.iter().filter(move |b| overlap(a, b));
        same.map(|b| Note {
            start: a.start.max(b.start),
            end: a.end.min(b.end),
            reason: a.reason.clone(),
        })
    });
    let mut all: Vec<_> = common.collect();
    for (notes, others) in [(&one, &other), (&other, &one)] {
        let alone = notes
            .iter()
            .filter(|a| !others.iter().any(|b| overlap(a, b)));
        all.extend(alone.cloned());
    }
    all
}

/// Both tracks together, from this time on, with silence in the gaps. Fails if the audio was deleted.
pub fn sound(record: &Record, start: Duration, samples: usize) -> Result<Vec<f32>> {
    let first = (start.as_secs_f64() * f64::from(Clip::RATE)).round() as usize;
    let mut mix = vec![0.0; samples];
    let mut sound = vec![0.0; samples];
    for mut tape in Tape::both(record, start)? {
        tape.play(first, &mut sound)?;
        for (mix, sound) in mix.iter_mut().zip(&sound) {
            *mix = (*mix + sound).clamp(-1.0, 1.0);
        }
    }
    Ok(mix)
}

/// What a search found in one meeting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub meeting: MeetingId,
    /// In the order of their start. Empty if only the title has the words.
    pub segments: Vec<SegmentId>,
    /// The first of them.
    pub first: Option<Quote>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quote {
    pub segment: Segment,
    /// The name of the speaker, if the user gave one.
    pub speaker: Option<String>,
}

/// The meetings with all words of `query`, the newest first: either in the title, or in what one
/// segment says together with the name that the user gave its speaker. A word also finds a longer one
/// that starts with it.
pub fn search(archive: &Archive, query: &str) -> Result<Vec<Found>> {
    let search = |id| {
        // One that cannot be read, or was just deleted, must not hide the others. The list tells why.
        let record = archive.open(id).ok()?;
        search_in(&record, query).ok().flatten()
    };
    Ok(archive
        .ids()?
        .into_iter()
        .rev()
        .filter_map(search)
        .collect())
}

fn search_in(record: &Record, query: &str) -> Result<Option<Found>> {
    // Without a word that has letters or digits, there is nothing to look for.
    let words = query.split_whitespace();
    let words: Vec<_> = words.filter(|word| !tokens(word).is_empty()).collect();
    if words.is_empty() {
        return Ok(None);
    }
    // Text can be found even if a note is damaged.
    let title = title(record).unwrap_or_default();
    let has_title = words.iter().all(|word| has(&title, word));
    let names = speakers::names(record).unwrap_or_default();
    // To know who speaks takes longer than the search, so only where it can matter.
    let labels = if names.is_empty() {
        speakers::Labels::default()
    } else {
        speakers::labels(record)?
    };
    let speaker = |id: SegmentId| {
        let (_, label) = labels.segments.iter().find(|(other, _)| other.id == id)?;
        let mut people = labels.people.iter();
        let person = people.find(|person| Some(person.id) == label.speaker)?;
        person.name.clone()
    };
    let is_name = |word: &&str| names.iter().any(|name| has(name, word));
    let segments = if words.iter().any(is_name) {
        let mut found: Option<BTreeSet<SegmentId>> = None;
        for word in words {
            let said = record.search(word)?;
            let mut with: BTreeSet<_> = said.iter().map(|segment| segment.id).collect();
            let named = labels.people.iter();
            let named =
                named.filter(|person| person.name.as_ref().is_some_and(|name| has(name, word)));
            let named: BTreeSet<_> = named.map(|person| person.id).collect();
            let by_name = labels.segments.iter().filter(|(_, label)| {
                label
                    .speaker
                    .is_some_and(|speaker| named.contains(&speaker))
            });
            with.extend(by_name.map(|(segment, _)| segment.id));
            if let Some(found) = &found {
                with.retain(|id| found.contains(id));
            }
            found = Some(with);
        }
        let found = found.unwrap_or_default();
        let segments = labels.segments.iter().map(|(segment, _)| segment);
        let segments = segments.filter(|segment| found.contains(&segment.id));
        segments.cloned().collect()
    } else {
        record.search(&words.join(" "))?
    };
    Ok((has_title || !segments.is_empty()).then(|| Found {
        meeting: record.id(),
        segments: segments.iter().map(|segment| segment.id).collect(),
        first: segments.into_iter().next().map(|segment| Quote {
            speaker: speaker(segment.id),
            segment,
        }),
    }))
}

/// Whether the text has the word, as the search index of a transcript sees it.
fn has(text: &str, word: &str) -> bool {
    let (text, word) = (tokens(text), tokens(word));
    let Some((last, before)) = word.split_last() else {
        return false;
    };
    text.windows(word.len()).any(|part| {
        let (end, start) = part.split_last().expect("a word has a token");
        start == before && end.starts_with(last.as_str())
    })
}

fn tokens(text: &str) -> Vec<String> {
    let text: String = text.nfd().filter(|c| !is_combining_mark(*c)).collect();
    let text = text.to_lowercase();
    let tokens = text.split(|c: char| !c.is_alphanumeric());
    tokens
        .filter(|token| !token.is_empty())
        .map(Into::into)
        .collect()
}

/// Text from a meeting cannot look like more than one line.
pub(crate) fn one_line(text: &str) -> String {
    let words = text.split(|c: char| c.is_whitespace() || c.is_control());
    let words: Vec<_> = words.filter(|word| !word.is_empty()).collect();
    words.join(" ")
}
