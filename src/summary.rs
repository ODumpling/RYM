//! Writes the summary, the decisions and the tasks of a meeting, each with the segments of the transcript
//! that it is from.
//!
//! A [`Job`] has a language model take notes of one part of the transcript after another, and then sum up
//! the notes. The model only ever sees and writes line numbers. What they stand for is decided here, and
//! every claim is checked against its segments at the end. See docs/summaries.md.

/// Without the text of the meeting, so that it cannot get into a log.
macro_rules! debug_without_text {
    ($($type:ident { $($field:ident: $show:expr),* }),* $(,)?) => {$(
        impl std::fmt::Debug for $type {
            fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.debug_struct(stringify!($type))
                    $(.field(stringify!($field), &$show(self)))*
                    .finish_non_exhaustive()
            }
        }
    )*};
}

mod evidence;
pub mod kept;
mod notes;
mod prompt;
mod repeats;
mod words;

use std::collections::{BTreeSet, HashSet};
use std::ops::Range;
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub use crate::archive::SegmentId;
use evidence::Evidence;
use notes::{Kind, Note};
pub use prompt::{Prompt, TEMPLATE};

/// What was said without a break, on the clock of the meeting.
#[derive(Clone, PartialEq, Eq)]
pub struct Segment {
    pub id: SegmentId,
    pub start: Duration,
    pub end: Duration,
    /// As the user sees them: a name that the user gave, or a label such as "Speaker 2". None if nobody
    /// knows.
    pub speaker: Option<String>,
    pub text: String,
    /// The speech recognition may have made it up from noise, or heard somebody far away.
    pub unclear: bool,
}

/// All of a meeting, in the order in which it was said.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Transcript {
    pub segments: Vec<Segment>,
    /// The times without a transcript, although somebody may have spoken.
    pub missing: Vec<Range<Duration>>,
}

/// To store it, use serde. A field that a later version adds is empty when it reads an older summary.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Summary {
    /// The answer to the instructions of the user, one sentence or item each.
    pub overview: Vec<Claim>,
    pub decisions: Vec<Claim>,
    pub tasks: Vec<Task>,
    /// What the summary does not know: the missing times of the transcript, and those of the segments that
    /// the model could not read.
    pub missing: Vec<Range<Duration>>,
}

impl Summary {
    pub fn is_incomplete(&self) -> bool {
        !self.missing.is_empty()
    }
}

/// Something that the language model wrote.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Claim {
    pub text: String,
    /// Segments of the transcript, in its order. They all exist.
    pub sources: Vec<SegmentId>,
    pub support: Support,
    /// Names, dates and numbers in the text that no clear source has.
    pub unsupported: Vec<String>,
}

/// How far the sources of a claim can be trusted. Only [`Support::Related`] needs no warning, but also there
/// only a reader can tell whether they say the same.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Support {
    /// The model named no segment that exists.
    #[default]
    Missing,
    /// The segments are about something else: they share no word with the claim.
    Unrelated,
    /// All of them are unclear, so perhaps nobody said it.
    Unclear,
    Related,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Task {
    pub what: Claim,
    /// None if nobody said it.
    pub owner: Option<Detail>,
    pub due: Option<Detail>,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Detail {
    pub text: String,
    /// Whether a clear source of the task has it. If not, show that it needs a check.
    pub supported: bool,
}

debug_without_text! {
    Segment { id: |s: &Segment| s.id },
    Transcript { segments: |t: &Transcript| t.segments.len() },
    Claim { sources: |c: &Claim| c.sources.clone(), support: |c: &Claim| c.support },
    Task { what: |t: &Task| t.what.clone() },
    Detail { supported: |d: &Detail| d.supported },
    Summary {
        overview: |s: &Summary| s.overview.clone(),
        decisions: |s: &Summary| s.decisions.clone(),
        tasks: |s: &Summary| s.tasks.clone()
    }
}

/// The language model. An error is fit for the user and has none of the text.
pub trait Writer {
    /// How many tokens the model has left for an answer to `prompt`, 0 if the prompt does not fit.
    fn room(&mut self, prompt: &Prompt) -> Result<usize, Failure>;

    /// Returns the whole answer.
    fn write(&mut self, prompt: &Prompt, max_tokens: usize) -> Result<String, Failure>;
}

#[derive(Debug)]
pub enum Failure {
    /// The user no longer wants it.
    Cancelled,
    /// The model did not come to an end within `max_tokens`. It would do the same again.
    Endless,
    Other(anyhow::Error),
}

/// The most tokens of an answer. Notes of one part take about 300.
const ANSWER: usize = 1024;

/// The most text of one part, in bytes. A small model overlooks more in a longer one, even if it fits.
const PART: usize = 4000;

/// The most lines of an overview.
const LINES: usize = 10;

/// The notes that are summed up at once: these, or a share of all of them if there are many. With more, a
/// small model writes about the first topics only, or the same line again and again.
const GROUP: usize = 15;
const MOST_GROUPS: usize = 5;

/// One summary in the making. After a failure or a cancellation, `run` goes on where it stopped, with the
/// same writer or another one.
pub struct Job {
    transcript: Transcript,
    instructions: String,
    /// The words of the transcript that are no names.
    common: HashSet<String>,
    /// The number of segments that the notes cover.
    read: usize,
    notes: Vec<Note>,
    /// Segments that the model could not take notes of.
    unread: Vec<usize>,
}

impl Job {
    /// `instructions` say what the overview is about: [`TEMPLATE`] or the user's own.
    pub fn new(transcript: Transcript, instructions: &str) -> Self {
        let texts = transcript.segments.iter().map(|segment| &segment.text);
        let words = texts.flat_map(|text| words::words(text));
        let common = words.filter(|word| word.is_common()).map(|word| word.lower);
        Self {
            common: common.collect(),
            transcript,
            instructions: instructions.trim().into(),
            read: 0,
            notes: Vec::new(),
            unread: Vec::new(),
        }
    }

    /// Whether it can go on for this request, or a new one must start.
    pub fn is_for(&self, transcript: &Transcript, instructions: &str) -> bool {
        self.transcript == *transcript && self.instructions == instructions.trim()
    }

    /// Calls `progress` with the share of the transcript that is read, from 0 to 1.
    pub fn run(
        &mut self,
        writer: &mut dyn Writer,
        mut progress: impl FnMut(f32),
    ) -> Result<Summary, Failure> {
        let mut most = usize::MAX;
        while self.read < self.transcript.segments.len() {
            progress(self.read as f32 / self.transcript.segments.len() as f32);
            let part = self.next_part(writer, most)?;
            let prompt = self.notes_prompt(part.clone());
            let mut notes = match writer.write(&prompt, ANSWER) {
                Ok(answer) => notes::parse(&answer, &part),
                Err(Failure::Endless) => Vec::new(),
                Err(failure) => return Err(failure),
            };
            notes.retain(|note| !prompt::is_from_example(&note.text, &self.common));
            // The model would do the same again with the same text, but not with less of it.
            if notes.is_empty() && part.len() > 1 {
                most = part.len() / 2;
                continue;
            } else if notes.is_empty() {
                self.unread.push(part.start);
            }
            self.notes.extend(notes);
            most = usize::MAX;
            self.read = part.end;
        }
        progress(1.0);
        let notes = repeats::merge(&self.notes);
        let overview = self.overview(&notes, writer)?;
        Ok(self.finish(&notes, &overview))
    }

    /// The most segments that fit, up to `most`.
    fn next_part(&self, writer: &mut dyn Writer, most: usize) -> Result<Range<usize>, Failure> {
        let rest = &self.transcript.segments[self.read..];
        let mut size = 0;
        let sizes = rest.iter().map(|segment| {
            size += segment.text.len();
            size
        });
        let count = sizes.take_while(|size| *size <= PART).count();
        let mut end = self.read + count.clamp(1, most);
        // Seldom more than once, for a small context or a language with many tokens.
        while end > self.read + 1 && writer.room(&self.notes_prompt(self.read..end))? < ANSWER {
            end = self.read + (end - self.read) / 2;
        }
        Ok(self.read..end)
    }

    fn notes_prompt(&self, part: Range<usize>) -> Prompt {
        prompt::notes(&self.transcript.segments[part], &self.instructions)
    }

    /// Goes through the meeting in its order, some notes at a time, so that the end counts as much as the
    /// start.
    fn overview(&self, notes: &[Note], writer: &mut dyn Writer) -> Result<Vec<Note>, Failure> {
        let size = notes.len().div_ceil(MOST_GROUPS).max(GROUP);
        let groups = notes.chunks(size);
        let lines = LINES / groups.len().max(1);
        let mut overview = Vec::new();
        for group in groups {
            overview.extend(self.sum_up(group, lines, writer)?);
        }
        Ok(repeats::merge(&overview))
    }

    /// Each sentence has the segments of the notes that it names. If the notes do not fit, it sums up each
    /// half first.
    fn sum_up(
        &self,
        notes: &[Note],
        lines: usize,
        writer: &mut dyn Writer,
    ) -> Result<Vec<Note>, Failure> {
        let prompt = prompt::overview(notes, &self.instructions, lines);
        if notes.len() > 1 && writer.room(&prompt)? < ANSWER {
            let (first, second) = notes.split_at(notes.len() / 2);
            let mut both = self.sum_up(first, lines, writer)?;
            both.extend(self.sum_up(second, lines, writer)?);
            let shorter = both.len() < notes.len();
            return if shorter {
                self.sum_up(&both, lines, writer)
            } else {
                Ok(both)
            };
        }
        let answer = match writer.write(&prompt, ANSWER) {
            Ok(answer) => answer,
            // Longer than it should be, but all of it is there.
            Err(Failure::Endless) => return Ok(notes.to_vec()),
            Err(failure) => return Err(failure),
        };
        let sentences = notes::sentences(&answer, &(0..notes.len())).into_iter();
        let notes = sentences.map(|(text, numbers)| Note {
            kind: Kind::Point,
            text,
            owner: None,
            due: None,
            sources: numbers
                .iter()
                .flat_map(|&note| notes[note].sources.clone())
                .collect(),
        });
        Ok(notes.collect())
    }

    fn sources(&self, indexes: &BTreeSet<usize>) -> Vec<&Segment> {
        let segments = indexes
            .iter()
            .map(|&index| &self.transcript.segments[index]);
        segments.collect()
    }

    fn claim(&self, text: &str, sources: &BTreeSet<usize>) -> Claim {
        let sources = self.sources(sources);
        let about = words::content(text);
        let related = |segment: &&Segment| !about.is_disjoint(&words::content(&segment.text));
        let support = if sources.is_empty() {
            Support::Missing
        } else if !sources.iter().any(related) {
            Support::Unrelated
        } else if sources.iter().all(|segment| segment.unclear) {
            Support::Unclear
        } else {
            Support::Related
        };
        Claim {
            text: text.into(),
            sources: sources.iter().map(|segment| segment.id).collect(),
            support,
            unsupported: Evidence::new(sources, &self.common).unsupported(text),
        }
    }

    fn task(&self, note: &Note) -> Task {
        let evidence = Evidence::new(self.sources(&note.sources), &self.common);
        let detail = |text: &Option<String>, supported: &dyn Fn(&str) -> bool| {
            let text = text.clone()?;
            let supported = supported(&text);
            Some(Detail { text, supported })
        };
        Task {
            what: self.claim(&note.text, &note.sources),
            owner: detail(&note.owner, &|owner| evidence.has_owner(owner)),
            due: detail(&note.due, &|due| evidence.has_date(due)),
        }
    }

    fn finish(&self, notes: &[Note], overview: &[Note]) -> Summary {
        let claim = |note: &Note| self.claim(&note.text, &note.sources);
        let of = |kind| notes.iter().filter(move |note| note.kind == kind);
        let unread = self.unread.iter().map(|&index| {
            let segment = &self.transcript.segments[index];
            segment.start..segment.end
        });
        let mut missing: Vec<_> = self
            .transcript
            .missing
            .iter()
            .cloned()
            .chain(unread)
            .collect();
        missing.sort_by_key(|range| range.start);
        Summary {
            overview: overview.iter().map(claim).collect(),
            decisions: of(Kind::Decision).map(claim).collect(),
            tasks: of(Kind::Task).map(|note| self.task(note)).collect(),
            missing,
        }
    }
}
