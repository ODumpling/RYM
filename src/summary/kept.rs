//! The summary of a saved meeting, kept with it in a note: what RYM wrote, what the user changed in it, and
//! its Markdown.
//!
//! A new summary never replaces the one that is there. It waits next to it until the user chooses, so it
//! cannot take away what they changed, or change now.

use std::fmt::Write;
use std::ops::Range;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{Claim, Detail, Segment, Summary, Support, Transcript};
use crate::archive::{Gap, Record, SegmentId, State};
use crate::review::{self, MARKDOWN, Reason};
use crate::speakers;

const NAME: &str = "summary";

/// Shorter gaps are left out of what the summary does not know. Every change of an input has one.
const SHORT: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// The one that the user reads and changes.
    pub current: Option<Version>,
    /// A newer one that the user has not accepted yet.
    pub next: Option<Version>,
}

/// One summary, with what the user changed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Version {
    /// When it was written, in milliseconds since 1970. It tells two versions of a meeting apart.
    pub id: u64,
    /// The [`fingerprint`] of the transcript that it is from.
    input: String,
    pub items: Vec<Item>,
    pub missing: Vec<Range<Duration>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    #[default]
    Overview,
    Decision,
    Task,
}

/// Who wrote something.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum By {
    #[default]
    Model,
    /// The model, and the user changed it.
    Both,
    User,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    /// Its number in this version.
    pub id: u32,
    pub kind: Kind,
    pub claim: Claim,
    /// Only a task has an owner and a date.
    pub owner: Option<Detail>,
    pub due: Option<Detail>,
    pub by: By,
    /// The user took it out, and can take that back.
    pub removed: bool,
}

debug_without_text! {
    Item { id: |i: &Item| i.id, claim: |i: &Item| i.claim.clone() },
}

/// What the user changes.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum Edit {
    Change { item: u32, words: Words },
    Add { kind: Kind, words: Words },
    Remove { item: u32 },
    Restore { item: u32 },
}

/// An empty owner or date is none.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct Words {
    pub text: String,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub due: String,
}

/// What the user says about a version that waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Choice {
    /// It replaces the one that is there, with everything that the user changed in that.
    Use,
    /// It goes away.
    Discard,
}

/// What the language model reads of a meeting: each segment with the speaker as the user sees them, but
/// without a guess, because it would become the owner of a task. An echo is left out where the other track
/// has the words.
pub fn transcript(record: &Record) -> Result<Transcript> {
    // In this order, what a retry finds meanwhile is there twice and not missing twice.
    let notes = review::notes(record)?;
    let mut labels = speakers::labels(record)?;
    review::leave_out_echoes(&mut labels);
    let segments = labels.segments.into_iter().map(|(segment, label)| {
        let sure = label.speaker.filter(|_| label.is_sure());
        let person = labels.people.iter().find(|person| Some(person.id) == sure);
        Segment {
            id: segment.id,
            start: segment.start,
            end: segment.end,
            speaker: person.map(speakers::Person::title),
            text: segment.text,
            unclear: segment.unclear,
        }
    });
    let segments = segments.collect();
    let missing = notes.into_iter().filter(|note| {
        // The user wanted a pause, and changing an input is no loss of words.
        let is_loss = !matches!(
            note.reason,
            Reason::Gap(_, Gap::Paused | Gap::Muted | Gap::InputChanged)
        );
        is_loss && note.end.saturating_sub(note.start) >= SHORT
    });
    let missing = join(missing.map(|note| note.start..note.end).collect());
    Ok(Transcript { segments, missing })
}

/// In their order, and those of both tracks together.
fn join(mut ranges: Vec<Range<Duration>>) -> Vec<Range<Duration>> {
    ranges.sort_by_key(|range| range.start);
    let mut joined: Vec<Range<Duration>> = Vec::new();
    for range in ranges {
        match joined.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => joined.push(range),
        }
    }
    joined
}

/// The same for the same transcript, also after a restart.
fn fingerprint(transcript: &Transcript) -> String {
    let segments = transcript.segments.iter().map(|segment| {
        (
            segment.id,
            segment.start,
            segment.end,
            &segment.speaker,
            &segment.text,
            segment.unclear,
        )
    });
    let all = (segments.collect::<Vec<_>>(), &transcript.missing);
    let all = serde_json::to_vec(&all).expect("it has only text and numbers");
    let hash = Sha256::digest(all);
    hash.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// Whether there is something to sum up, and nothing that will soon change it.
pub fn is_ready(record: &Record) -> Result<bool> {
    let changes = matches!(record.state()?, State::Recording | State::Processing);
    Ok(!changes && !record.segments()?.is_empty())
}

impl Kept {
    pub fn of(record: &Record) -> Result<Self> {
        Ok(record.note(NAME)?.unwrap_or_default())
    }

    fn save(&self, record: &Record) -> Result<()> {
        record.set_note(NAME, self)
    }

    fn current(&mut self, version: u64) -> Result<&mut Version> {
        let current = self.current.as_mut();
        // The window can be older than the last choice.
        let current = current.filter(|current| current.id == version);
        current.context("this summary was replaced meanwhile")
    }
}

// Only one thread at a time may do one of these for a meeting.

/// Keeps what the model wrote about `transcript`.
pub fn add(record: &Record, transcript: &Transcript, summary: Summary, now: u64) -> Result<()> {
    // One that cannot be read must not stop the new one.
    let mut kept = Kept::of(record).unwrap_or_default();
    let last = [&kept.current, &kept.next].into_iter().flatten();
    let last = last.map(|version| version.id).max().unwrap_or_default();
    let version = Version::new(transcript, summary, now.max(last + 1));
    if kept.current.is_none() {
        kept.current = Some(version);
    } else {
        kept.next = Some(version);
    }
    kept.save(record)
}

pub fn edit(record: &Record, version: u64, edit: Edit) -> Result<()> {
    let mut kept = Kept::of(record)?;
    kept.current(version)?.edit(edit)?;
    kept.save(record)
}

/// `version` is the one that waits.
pub fn choose(record: &Record, version: u64, choice: Choice) -> Result<()> {
    let mut kept = Kept::of(record)?;
    let next = kept.next.take_if(|next| next.id == version);
    let next = next.context("this summary was replaced meanwhile")?;
    match (choice, &mut kept.current) {
        // The user has seen what the changed transcript gives, and wants the old one.
        (Choice::Discard, Some(current)) => current.input = next.input,
        (Choice::Use, current) => *current = Some(next),
        (Choice::Discard, None) => {}
    }
    kept.save(record)
}

impl Version {
    fn new(transcript: &Transcript, summary: Summary, id: u64) -> Self {
        let claims = |kind, claims: Vec<Claim>| {
            claims.into_iter().map(move |claim| Item {
                kind,
                claim,
                ..Item::default()
            })
        };
        let tasks = summary.tasks.into_iter().map(|task| Item {
            kind: Kind::Task,
            claim: task.what,
            owner: task.owner,
            due: task.due,
            ..Item::default()
        });
        let items = claims(Kind::Overview, summary.overview)
            .chain(claims(Kind::Decision, summary.decisions))
            .chain(tasks);
        let numbered = (1..).zip(items).map(|(id, item)| Item { id, ..item });
        Self {
            id,
            input: fingerprint(transcript),
            items: numbered.collect(),
            missing: join(summary.missing),
        }
    }

    /// Whether the transcript, a name or what is missing is another one now.
    pub fn is_outdated(&self, transcript: &Transcript) -> bool {
        self.input != fingerprint(transcript)
    }

    /// Whether the user changed it.
    pub fn is_edited(&self) -> bool {
        let mut items = self.items.iter();
        items.any(|item| item.removed || item.by != By::Model)
    }

    /// What the user has not taken out.
    pub fn shown(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|item| !item.removed)
    }

    fn item(&mut self, id: u32) -> Result<&mut Item> {
        let item = self.items.iter_mut().find(|item| item.id == id);
        item.context("this is not in the summary any more")
    }

    fn edit(&mut self, edit: Edit) -> Result<()> {
        match edit {
            Edit::Change { item: id, words } => self.item(id)?.change(&words)?,
            Edit::Remove { item: id } => self.item(id)?.removed = true,
            Edit::Restore { item: id } => self.item(id)?.removed = false,
            Edit::Add { kind, words } => {
                let last = self.items.iter().map(|item| item.id).max();
                let mut item = Item {
                    id: last.unwrap_or_default() + 1,
                    kind,
                    by: By::User,
                    ..Item::default()
                };
                item.change(&words)?;
                self.items.push(item);
            }
        }
        Ok(())
    }

    /// Says what the summary does not know, if there is something.
    pub fn lacks(&self) -> Option<String> {
        const MOST: usize = 5;
        if self.missing.is_empty() {
            return None;
        }
        let times = self.missing.iter().take(MOST);
        let times = times.map(|time| {
            let (start, end) = (review::clock(time.start), review::clock(time.end));
            format!("{start} to {end}")
        });
        let mut times: Vec<_> = times.collect();
        if self.missing.len() > MOST {
            times.push(format!("{} more", self.missing.len() - MOST));
        }
        Some(format!(
            "The transcript is incomplete, so this can miss something. Not in it: {}.",
            list(&times)
        ))
    }
}

impl Item {
    /// Takes the words of the user. A warning about something that is still there stays, and what they
    /// wrote themselves needs none.
    fn change(&mut self, words: &Words) -> Result<()> {
        let [text, owner, due] =
            [&words.text, &words.owner, &words.due].map(|text| review::one_line(text));
        ensure!(!text.is_empty(), "there is no text");
        let has = |detail: &String| text.to_lowercase().contains(&detail.to_lowercase());
        self.claim.unsupported.retain(has);
        let detail = |before: &Option<Detail>, text: String| {
            let same = before.clone().filter(|before| before.text == text);
            let new = (!text.is_empty()).then_some(Detail {
                text,
                supported: true,
            });
            same.or(new)
        };
        if self.kind == Kind::Task {
            self.owner = detail(&self.owner, owner);
            self.due = detail(&self.due, due);
        }
        self.claim.text = text;
        if self.by == By::Model {
            self.by = By::Both;
        }
        Ok(())
    }

    /// Why it can be wrong, in sentences for the user. RYM only compares words, so without any it can be
    /// wrong too.
    pub fn doubts(&self) -> Vec<String> {
        if self.by == By::User {
            return Vec::new();
        }
        let mut doubts = Vec::new();
        match self.claim.support {
            Support::Missing => {
                return vec!["The language model named no line of the transcript for this.".into()];
            }
            Support::Unrelated => {
                doubts.push("The linked lines seem to be about something else.".into());
            }
            Support::Unclear => {
                doubts.push("Nobody was clearly heard there, so this can be wrong.".into());
            }
            Support::Related => {}
        }
        let quote = |text: &String| format!("“{text}”");
        if !self.claim.unsupported.is_empty() {
            let unsupported: Vec<_> = self.claim.unsupported.iter().map(quote).collect();
            doubts.push(format!("Not in the linked lines: {}.", list(&unsupported)));
        }
        let unsupported = |detail: &Option<Detail>| {
            let detail = detail.as_ref().filter(|detail| !detail.supported)?;
            Some(quote(&detail.text))
        };
        if let Some(owner) = unsupported(&self.owner) {
            doubts.push(format!(
                "The linked lines do not show that {owner} has to do it."
            ));
        }
        if let Some(due) = unsupported(&self.due) {
            doubts.push(format!("The linked lines do not say {due}."));
        }
        doubts
    }
}

/// What the user must know about every summary.
pub const CAUTION: &str = "A language model on this Mac wrote this, and it makes mistakes. RYM only looks \
                           for its names, dates and numbers in the linked lines. So check also what has no \
                           warning.";

pub const OUTDATED: &str =
    "The transcript or its speakers have changed since this summary was written.";

/// The current summary as Markdown, with the time of each source and every warning.
pub fn markdown(record: &Record) -> Result<String> {
    let kept = Kept::of(record)?;
    let version = kept.current.context("there is no summary")?;
    let transcript = transcript(record)?;
    let escape = |text: &str| MARKDOWN.escape(text);
    let note = |text: &str| format!("*{}*", escape(text));
    let mut parts = MARKDOWN.header(record)?;
    parts.push(note(CAUTION));
    parts.extend(version.lacks().as_deref().map(note));
    if version.is_outdated(&transcript) {
        parts.push(note(OUTDATED));
    }
    for (kind, title) in [
        (Kind::Overview, "Overview"),
        (Kind::Decision, "Decisions"),
        (Kind::Task, "Tasks"),
    ] {
        let items: Vec<_> = version.shown().filter(|item| item.kind == kind).collect();
        if items.is_empty() {
            continue;
        }
        parts.push(format!("## {title}"));
        let lines = items.into_iter().map(|item| {
            let mut line = String::from(if kind == Kind::Task { "- [ ] " } else { "- " });
            line += &MARKDOWN.escape_start(&item.claim.text);
            if kind == Kind::Task {
                let said = |detail: &Option<Detail>| {
                    let text = detail.as_ref().map(|detail| escape(&detail.text));
                    text.unwrap_or_else(|| "not specified".into())
                };
                let _ = write!(
                    line,
                    " **Owner:** {}. **Due:** {}.",
                    said(&item.owner),
                    said(&item.due)
                );
            }
            let times = times(item, &transcript);
            if !times.is_empty() {
                let _ = write!(line, " {}", escape(&format!("[{}]", times.join(", "))));
            }
            for doubt in item.doubts() {
                let _ = write!(line, " {}", note(&format!("({doubt})")));
            }
            line
        });
        parts.push(lines.collect::<Vec<_>>().join("\n"));
    }
    Ok(parts.join("\n\n") + "\n")
}

fn times(item: &Item, transcript: &Transcript) -> Vec<String> {
    let place = |id: &SegmentId| {
        let mut segments = transcript.segments.iter();
        segments.find(|segment| segment.id == *id)
    };
    let sources = item.claim.sources.iter().filter_map(place);
    let mut times: Vec<_> = sources
        .map(|segment| review::clock(segment.start))
        .collect();
    times.dedup();
    times
}

/// Such as "A, B and C".
fn list(texts: &[String]) -> String {
    match texts {
        [] => String::new(),
        [only] => only.clone(),
        [before @ .., last] => format!("{} and {last}", before.join(", ")),
    }
}
