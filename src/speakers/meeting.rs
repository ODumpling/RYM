//! The speakers of a saved meeting: found in its audio, and kept with it in two notes. One has what
//! RYM found and the other what the user corrected, so no retry touches the second.

use std::collections::BTreeSet;
use std::time::Duration;

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use super::{Analysis, Analyzer, Edits, Label, Network, Person, Span, SpeakerId};
use crate::archive::{Record, Segment, SegmentId};
use crate::audio::Clip;
use crate::meeting::Track;

const FOUND: &str = "speakers";
const EDITS: &str = "speaker-edits";

/// How the tries to find the speakers ended.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Found {
    /// The last one that worked. `None` if nobody tried, or none did.
    pub analysis: Option<Analysis>,
    /// Why the last try failed.
    pub problem: Option<String>,
    /// Who was in an earlier analysis but not in the last one. If a later one finds them again, they
    /// are the same people, with what the user corrected.
    missed: Analysis,
}

/// Who says what in a transcript.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Labels {
    pub people: Vec<Person>,
    /// In the order of their start.
    pub segments: Vec<(Segment, Label)>,
}

impl Found {
    pub fn of(record: &Record) -> Result<Self> {
        Ok(record.note(FOUND)?.unwrap_or_default())
    }

    /// Keeps a new analysis, in which the people have the numbers that they had before. Nobody may
    /// [`edit`] the same meeting meanwhile.
    pub fn save(record: &Record, mut analysis: Analysis) -> Result<()> {
        // One that cannot be read must not stop the new one.
        let found = Self::of(record).unwrap_or_default();
        let before = found.analysis.clone().unwrap_or_default();
        analysis.keep_speakers(&before, &found.missed, &edits(record)?);
        let mut missed = found.everybody();
        let is_missed = |id| analysis.speakers.iter().all(|speaker| speaker.id != id);
        missed.speakers.retain(|speaker| is_missed(speaker.id));
        missed.turns.retain(|turn| is_missed(turn.speaker));
        let found = Self {
            analysis: Some(analysis),
            problem: None,
            missed,
        };
        record.set_note(FOUND, &found)
    }

    /// Everybody whom an analysis ever found, each with their turns in the last one that did.
    fn everybody(self) -> Analysis {
        let mut all = self.analysis.unwrap_or_default();
        all.speakers.extend(self.missed.speakers);
        all.turns.extend(self.missed.turns);
        all
    }

    /// Keeps why it failed, next to what an earlier try found.
    pub fn fail(record: &Record, problem: &str) -> Result<()> {
        let found = Self {
            problem: Some(problem.into()),
            ..Self::of(record).unwrap_or_default()
        };
        record.set_note(FOUND, &found)
    }
}

/// Finds the speakers in the audio of a meeting that does not record any more. `go_on` is asked for
/// each second of sound and before the network hears the rest, with how much was heard. If it says
/// no, there is no result.
pub fn find(
    record: &Record,
    network: &Network,
    go_on: &mut dyn FnMut(Duration) -> bool,
) -> Result<Option<Analysis>> {
    let mut analyzer = Analyzer::new(network)?;
    let all = play(record, &mut |at, [microphone, system]| {
        let goes_on = go_on(at);
        if goes_on {
            analyzer.feed(microphone, system);
        }
        goes_on
    })?;
    if !all {
        return Ok(None);
    }
    let length = record.meeting()?.length;
    let Some(analysis) = analyzer.finish_while(&mut || go_on(length)) else {
        return Ok(None);
    };
    // With a damaged model. JSON has no such numbers, so nobody could read the result.
    let mut turns = analysis.turns.iter();
    ensure!(
        turns.all(|turn| turn.certainty.is_finite()),
        "the speaker model does not work"
    );
    Ok(Some(analysis))
}

/// What the user corrects.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum Edit {
    /// An empty name takes the name away.
    Rename { speaker: SpeakerId, name: String },
    /// Both are the same person, with the name of `into` if it has one.
    Merge { speaker: SpeakerId, into: SpeakerId },
    /// Takes back a merge of this speaker into another.
    Separate { speaker: SpeakerId },
    /// The segment is from this speaker, whatever any analysis says. `None` is a person whom RYM did
    /// not find.
    Assign {
        segment: SegmentId,
        speaker: Option<SpeakerId>,
    },
    /// Takes back an `Assign`.
    Release { segment: SegmentId },
}

/// Saves a correction. Only one thread at a time may do that for a meeting.
pub fn edit(record: &Record, edit: Edit) -> Result<()> {
    let found = Found::of(record)?;
    let mut edits = edits(record)?;
    let analysis = found.analysis.clone().unwrap_or_default();
    let labels = label(record.segments()?, &analysis, &edits);
    // The window can be older than the last analysis.
    let person = |speaker: SpeakerId| {
        let exists = labels.people.iter().any(|person| person.id == speaker);
        ensure!(exists, "this speaker is not in the meeting any more");
        Ok(speaker)
    };
    match edit {
        Edit::Rename { speaker, name } => edits.rename(person(speaker)?, &name),
        Edit::Merge { speaker, into } => edits.merge(person(speaker)?, person(into)?),
        Edit::Separate { speaker } => edits.separate(speaker),
        Edit::Assign { segment, speaker } => {
            let mut segments = labels.segments.iter();
            ensure!(
                segments.any(|(other, _)| other.id == segment),
                "this text is not in the meeting"
            );
            let speaker = match speaker {
                Some(speaker) => person(speaker)?,
                None => edits.add(&found.everybody()),
            };
            edits.assign(segment, speaker);
        }
        Edit::Release { segment } => edits.release(segment),
    }
    record.set_note(EDITS, &edits)
}

fn edits(record: &Record) -> Result<Edits> {
    Ok(record.note(EDITS)?.unwrap_or_default())
}

/// The transcript with its speakers. Without an analysis, only the user has given it some.
pub fn labels(record: &Record) -> Result<Labels> {
    let analysis = Found::of(record)?.analysis.unwrap_or_default();
    Ok(label(record.segments()?, &analysis, &edits(record)?))
}

fn label(segments: Vec<Segment>, analysis: &Analysis, edits: &Edits) -> Labels {
    let label = |segment: &Segment| analysis.label(Span::from(segment), edits);
    let mut segments: Vec<_> = segments
        .into_iter()
        .map(|segment| {
            let label = label(&segment);
            (segment, label)
        })
        .collect();

    // The text of an unclear segment may be made up from noise. So it is no proof that somebody spoke.
    // Only the user can know that.
    let heard: BTreeSet<_> = segments
        .iter()
        .flat_map(|(segment, label)| {
            let speaker = label.speaker.filter(|_| !segment.unclear || label.by_user);
            let others = label.others.iter().filter(|_| !segment.unclear);
            speaker.into_iter().chain(others.copied())
        })
        .collect();
    for (segment, label) in &mut segments {
        if segment.unclear {
            label.speaker.take_if(|speaker| !heard.contains(speaker));
            label.others.retain(|speaker| heard.contains(speaker));
            if !label.by_user {
                label.certainty = 0.0;
            }
        }
    }
    let mut people = edits.people(analysis);
    people.retain(|person| person.name.is_some() || heard.contains(&person.id));
    Labels { people, segments }
}

impl From<&Segment> for Span {
    fn from(segment: &Segment) -> Self {
        Self {
            segment: segment.id,
            place: segment.track.into(),
            start: segment.start,
            end: segment.end,
        }
    }
}

const RATE: usize = Clip::RATE as usize;

/// Plays both tracks from the start of the meeting to its end, a second at a time, with silence where
/// one has no sound. Returns whether `hear` wanted all of it.
fn play(record: &Record, hear: &mut dyn FnMut(Duration, [&[f32]; 2]) -> bool) -> Result<bool> {
    let length = record.meeting()?.length;
    let tracks = record.tracks()?;
    let mut tapes = [Track::Microphone, Track::System].map(|track| Tape {
        track: tracks.contains(&track).then_some(track),
        next: 0,
        rest: (0, Vec::new()),
    });
    let mut sound = [[0.0; RATE]; 2];
    for second in 0..length.as_secs_f64().ceil() as usize {
        for (tape, sound) in tapes.iter_mut().zip(&mut sound) {
            tape.play(record, second * RATE, sound)?;
        }
        let [microphone, system] = &sound;
        if !hear(Duration::from_secs(second as u64), [microphone, system]) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A track on the clock of the meeting. Its samples have their own, because it can have gaps, and
/// devices do not run at the same speed.
struct Tape {
    /// `None` if it never recorded.
    track: Option<Track>,
    /// The next sample to read.
    next: u64,
    /// What was read and not played yet, and its place.
    rest: (usize, Vec<f32>),
}

impl Tape {
    /// Fills `sound` with what was heard from `start` on.
    fn play(&mut self, record: &Record, start: usize, sound: &mut [f32]) -> Result<()> {
        sound.fill(0.0);
        let Some(track) = self.track else {
            return Ok(());
        };
        let end = start + sound.len();
        loop {
            let (at, samples) = &self.rest;
            let from = start.max(*at);
            let until = end.min(at + samples.len());
            if from < until {
                sound[from - start..until - start].copy_from_slice(&samples[from - at..until - at]);
            }
            if at + samples.len() > end {
                return Ok(());
            }
            let Some((at, samples)) = record.sound(track, self.next, RATE)? else {
                return Ok(());
            };
            self.next += samples.len() as u64;
            self.rest = ((at.as_secs_f64() * RATE as f64).round() as usize, samples);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::super::{Place, Speaker, Turn};
    use super::*;
    use crate::archive::{Archive, Ended, Heard, Recorder, Step, Transcript};
    use crate::live;
    use crate::meeting::{Buffer, Event, HostTime, Why};

    const START: HostTime = HostTime(7_000_000_000);

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("rym-speakers-{name}-{}", std::process::id());
            Self(std::env::temp_dir().join(name))
        }

        fn create(&self) -> Record {
            Archive::new(self.0.clone()).create().unwrap()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn milliseconds(time: u64) -> Duration {
        Duration::from_millis(time)
    }

    fn sound(track: Track, at: u64, loudness: f32) -> Event {
        Event::Audio(Buffer {
            track,
            at: START + milliseconds(at),
            samples: vec![loudness; 1600],
        })
    }

    /// The loudness in the middle of each 100 ms.
    fn heard(record: &Record) -> [Vec<f32>; 2] {
        let mut heard = [Vec::new(), Vec::new()];
        let all = play(record, &mut |_, sound| {
            for (heard, sound) in heard.iter_mut().zip(sound) {
                heard.extend(sound.chunks(1600).map(|part| (part[800] * 10.0).round()));
            }
            true
        });
        assert!(all.unwrap());
        heard
    }

    #[test]
    fn both_tracks_are_played_on_one_clock_with_silence_in_the_gaps() {
        let folder = Folder::new("clock");
        let mut recorder = Recorder::new(folder.create(), START);
        for part in 0..12 {
            // The system audio begins later, and the microphone pauses after 0.5 s for 1 s.
            let pause = if part < 5 { 0 } else { 1000 };
            let microphone = sound(Track::Microphone, part * 100 + pause, 0.5);
            if part == 5 {
                let (track, at) = (Track::Microphone, START + milliseconds(500));
                let why = Why::Paused;
                recorder.on(&Event::Off { track, at, why }).unwrap();
            }
            recorder.on(&microphone).unwrap();
            let system = sound(Track::System, part * 100 + 300, 0.2);
            recorder.on(&system).unwrap();
        }
        let end = START + milliseconds(2500);
        let record = recorder.end(end, Ended::Stopped).unwrap();

        let parts = |parts: &[(f32, usize)]| -> Vec<f32> {
            let parts = parts.iter();
            parts
                .flat_map(|&(loudness, times)| vec![loudness; times])
                .collect()
        };
        let [microphone, system] = heard(&record);
        assert_eq!(
            microphone,
            parts(&[(5.0, 5), (0.0, 10), (5.0, 7), (0.0, 8)])
        );
        assert_eq!(system, parts(&[(0.0, 3), (2.0, 12), (0.0, 15)]));

        let mut asked = Vec::new();
        let all = play(&record, &mut |at, _| {
            asked.push(at.as_secs());
            at.as_secs() < 1
        });
        assert!(!all.unwrap());
        assert_eq!(asked, [0, 1]);
    }

    #[test]
    fn a_track_that_never_recorded_is_silent_and_deleted_audio_is_an_error() {
        let folder = Folder::new("one-track");
        let mut recorder = Recorder::new(folder.create(), START);
        recorder.on(&sound(Track::System, 0, 0.5)).unwrap();
        let end = START + milliseconds(100);
        let record = recorder.end(end, Ended::Stopped).unwrap();
        let [microphone, system] = heard(&record);
        assert_eq!((microphone[0], system[0]), (0.0, 5.0));
        record.delete_audio().unwrap();
        assert!(play(&record, &mut |_, _| true).is_err());
    }

    const ONE: SpeakerId = SpeakerId(1);
    const TWO: SpeakerId = SpeakerId(2);

    /// Everybody is in the call and speaks for 10 s, one after the other.
    fn analysis(speakers: &[SpeakerId]) -> Analysis {
        let place = Place::There;
        let turn = |(index, &speaker): (usize, &SpeakerId)| Turn {
            start: Duration::from_secs(index as u64 * 10),
            end: Duration::from_secs(index as u64 * 10 + 10),
            speaker,
            certainty: 0.9,
        };
        Analysis {
            speakers: speakers.iter().map(|&id| Speaker { id, place }).collect(),
            turns: speakers.iter().enumerate().map(turn).collect(),
        }
    }

    fn segment(id: u64, start: u64, unclear: bool) -> Segment {
        Segment {
            id: SegmentId(id),
            track: Track::System,
            start: Duration::from_secs(start),
            end: Duration::from_secs(start + 5),
            text: "Thank you.".into(),
            unclear,
        }
    }

    fn numbers(labels: &Labels) -> Vec<u32> {
        labels.people.iter().map(|person| person.id.0).collect()
    }

    #[test]
    fn unclear_text_alone_makes_no_speaker() {
        let analysis = analysis(&[ONE, TWO]);
        let segments = vec![
            segment(1, 0, false),
            segment(2, 5, true),
            segment(3, 10, true),
        ];
        let mut edits = Edits::default();
        let labels = label(segments.clone(), &analysis, &edits);
        assert_eq!(numbers(&labels), [1]);
        let said_by = |labels: &Labels| -> Vec<_> {
            let segments = labels.segments.iter();
            segments
                .map(|(_, label)| (label.speaker, label.is_sure()))
                .collect()
        };
        // The second is a guess, because somebody who is there may have said it.
        let expected = [(Some(ONE), true), (Some(ONE), false), (None, false)];
        assert_eq!(said_by(&labels), expected);

        // The user knows better.
        edits.assign(SegmentId(3), TWO);
        let labels = label(segments, &analysis, &edits);
        assert_eq!(numbers(&labels), [1, 2]);
        assert_eq!(said_by(&labels)[2], (Some(TWO), true));

        // A correction does not make the wrong guess a person.
        edits.assign(SegmentId(3), ONE);
        let segments = vec![segment(1, 0, false), segment(3, 10, true)];
        let labels = label(segments, &analysis, &edits);
        assert_eq!(numbers(&labels), [1]);
        assert_eq!(labels.segments[1].1.others, []);
    }

    /// A meeting of 30 s with a word every 10 s.
    fn transcribed(folder: &Folder) -> Record {
        let mut recorder = Recorder::new(folder.create(), START);
        for part in 0..300 {
            let loudness = if part % 100 < 20 { 0.5 } else { 0.0 };
            recorder
                .on(&sound(Track::System, part * 100, loudness))
                .unwrap();
        }
        let end = START + Duration::from_secs(30);
        let mut transcript = Transcript::new(recorder.end(end, Ended::Stopped).unwrap());
        let mut read = |samples: &[f32]| {
            let mut segments = Vec::new();
            for (index, second) in samples.chunks(RATE).enumerate() {
                if second.get(RATE / 2).is_some_and(|sample| *sample > 0.1) {
                    segments.push(live::Segment {
                        start: Duration::from_secs(index as u64),
                        end: Duration::from_secs(index as u64 + 1),
                        text: "Yes.".into(),
                    });
                }
            }
            let is_clear = true;
            Ok(Some(Heard { segments, is_clear }))
        };
        while transcript.step(&mut read).unwrap() != Step::Finished {}
        transcript.into_record()
    }

    #[test]
    fn corrections_survive_a_failed_and_a_new_analysis() {
        let folder = Folder::new("edits");
        let record = transcribed(&folder);
        assert_eq!(Found::of(&record).unwrap(), Found::default());
        const THREE: SpeakerId = SpeakerId(3);
        Found::save(&record, analysis(&[ONE, TWO, THREE])).unwrap();
        let who = || -> Vec<(String, bool)> {
            let labels = labels(&record).unwrap();
            let title = |id| labels.people.iter().find(|person| Some(person.id) == id);
            let segments = labels.segments.iter();
            segments
                .map(|(_, label)| (title(label.speaker).unwrap().title(), label.by_user))
                .collect()
        };
        let found = |name: &str| (name.to_owned(), false);
        let first = record.segments().unwrap()[0].id;
        assert_eq!(who()[0], found("Speaker 1"));
        assert_eq!(who().last(), Some(&found("Speaker 3")));

        let name = "Anna".into();
        edit(&record, Edit::Rename { speaker: TWO, name }).unwrap();
        let merge = Edit::Merge {
            speaker: THREE,
            into: ONE,
        };
        edit(&record, merge).unwrap();
        let assign = |speaker| Edit::Assign {
            segment: first,
            speaker,
        };
        edit(&record, assign(Some(TWO))).unwrap();
        let corrected = who();
        assert_eq!(corrected[0], ("Anna".into(), true));
        assert_eq!(corrected.last(), Some(&found("Speaker 1")));

        Found::fail(&record, "no model").unwrap();
        let found_now = Found::of(&record).unwrap();
        assert_eq!(found_now.problem.as_deref(), Some("no model"));
        assert_eq!(found_now.analysis, Some(analysis(&[ONE, TWO, THREE])));
        assert_eq!(who(), corrected);

        // The new one gives the same people other numbers.
        Found::save(&record, analysis(&[THREE, ONE, TWO])).unwrap();
        assert_eq!(Found::of(&record).unwrap().problem, None);
        assert_eq!(who(), corrected);

        // Everything can be taken back.
        edit(&record, assign(None)).unwrap();
        assert_eq!(who()[0], ("Speaker 4".into(), true));
        edit(&record, Edit::Release { segment: first }).unwrap();
        edit(&record, Edit::Separate { speaker: THREE }).unwrap();
        assert_eq!(who()[0], found("Speaker 1"));
        assert_eq!(who().last(), Some(&found("Speaker 3")));
        assert_eq!(numbers(&labels(&record).unwrap()), [1, 2, 3]);

        // Of a window that is out of date.
        assert!(edit(&record, assign(Some(SpeakerId(9)))).is_err());
        let segment = SegmentId(99);
        assert!(
            edit(
                &record,
                Edit::Assign {
                    segment,
                    speaker: None
                }
            )
            .is_err()
        );
    }

    #[test]
    fn who_is_missed_by_one_analysis_is_the_same_person_in_a_later_one() {
        let folder = Folder::new("missed");
        let record = transcribed(&folder);
        const THREE: SpeakerId = SpeakerId(3);
        Found::save(&record, analysis(&[ONE, TWO, THREE])).unwrap();
        let name = "Anna".into();
        edit(&record, Edit::Rename { speaker: TWO, name }).unwrap();

        // Twice, because the second one has nothing of them to compare with either.
        for _ in 0..2 {
            Found::save(&record, analysis(&[ONE])).unwrap();
            assert_eq!(numbers(&labels(&record).unwrap()), [1, 2]);
        }
        // Nobody else gets the number of Speaker 3, who can come back too.
        let assign = Edit::Assign {
            segment: record.segments().unwrap()[0].id,
            speaker: None,
        };
        edit(&record, assign).unwrap();
        assert_eq!(numbers(&labels(&record).unwrap()), [1, 2, 4]);

        Found::save(&record, analysis(&[THREE, ONE, TWO])).unwrap();
        let found = Found::of(&record).unwrap();
        assert_eq!(found.analysis, Some(analysis(&[ONE, TWO, THREE])));
        assert_eq!(found.missed, Analysis::default());
        let people = labels(&record).unwrap().people;
        assert_eq!(people[1].name.as_deref(), Some("Anna"));
    }
}
