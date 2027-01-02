//! A transcript as plain text or Markdown, to copy or to save.

use std::fmt::Write;
use std::ops::RangeInclusive;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Deserialize;

use super::{Note, local_time, notes, one_line, title};
use crate::archive::{Record, Segment, SegmentId};
use crate::meeting::Track;
use crate::speakers::{self, Label, Labels};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Format {
    Plain,
    Markdown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Style {
    pub format: Format,
    pub times: bool,
    pub speakers: bool,
}

/// What to write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Text {
    /// All of it, below the title, the date and the length.
    Meeting,
    /// Only from this segment to that one, with what is missing between them.
    Part(RangeInclusive<SegmentId>),
}

enum Line {
    Note(Note),
    Said(Segment, Label),
}

/// The transcript as text. What is unclear, a guess, or missing is marked. An echo is left out if the
/// other track has text from at least half of its time, and the last line says how many are.
pub fn text(record: &Record, what: &Text, style: Style) -> Result<String> {
    // In this order, what a retry finds meanwhile is there twice and not missing twice.
    let mut notes = notes(record)?;
    let mut labels = speakers::labels(record)?;
    let header = match what {
        Text::Meeting => style.header(record)?,
        Text::Part(range) => {
            let count = labels.segments.len();
            labels.segments = part(labels.segments, range)?;
            // All lines are all of the transcript, also what is missing before and after them.
            if labels.segments.len() != count {
                let (start, end) = span(&labels.segments);
                notes.retain(|note| note.start < end && start < note.end);
            }
            Vec::new()
        }
    };

    let echoes = leave_out_echoes(&mut labels);
    let segments = std::mem::take(&mut labels.segments).into_iter();
    let mut lines: Vec<_> = notes.into_iter().map(Line::Note).collect();
    lines.extend(segments.map(|(segment, label)| Line::Said(segment, label)));
    // A note goes before what is said at the same time.
    lines.sort_by_key(|line| match line {
        Line::Note(note) => note.start,
        Line::Said(segment, _) => segment.start,
    });

    let mut all = header;
    let body = lines.iter().map(|line| match line {
        Line::Note(note) => style.note(Some(note.start), &note.to_string()),
        Line::Said(segment, label) => style.said(segment, label, &labels),
    });
    let mut body: Vec<_> = body.collect();
    if echoes > 0 {
        let parts = if echoes == 1 {
            "1 part"
        } else {
            &format!("{echoes} parts")
        };
        body.push(style.note(
            None,
            &format!(
                "Left out {parts} where the microphone only heard the loudspeakers. The same words \
                 are here from the sound of {}.",
                computer!()
            ),
        ));
    }
    let gap = match style.format {
        Format::Plain => "\n",
        Format::Markdown => "\n\n",
    };
    if !all.is_empty() && !body.is_empty() {
        let last = all.len() - 1;
        all[last].push_str(if style.format == Format::Plain {
            "\n"
        } else {
            ""
        });
    }
    all.extend(body);
    Ok(all.join(gap) + "\n")
}

/// Takes out the echoes where the other track has text from at least half of their time. Returns how many.
pub(crate) fn leave_out_echoes(labels: &mut Labels) -> usize {
    let segments = labels.segments.iter();
    let system: Vec<_> = segments
        .filter(|(segment, _)| segment.track == Track::System)
        .map(|(segment, _)| segment.start..segment.end)
        .collect();
    let before = labels.segments.len();
    labels.segments.retain(|(segment, label)| {
        let same_time = system.iter().map(|at| {
            let (start, end) = (at.start.max(segment.start), at.end.min(segment.end));
            end.saturating_sub(start)
        });
        let most = (segment.end - segment.start) / 2;
        !label.echo || same_time.sum::<Duration>() < most
    });
    before - labels.segments.len()
}

/// For another document about a meeting.
pub(crate) const MARKDOWN: Style = Style {
    format: Format::Markdown,
    times: true,
    speakers: true,
};

/// From when to when the segments of a [`Text::Part`] are, in the time of the meeting.
pub fn times(record: &Record, range: &RangeInclusive<SegmentId>) -> Result<(Duration, Duration)> {
    Ok(span(&part(speakers::labels(record)?.segments, range)?))
}

fn part(
    mut segments: Vec<(Segment, Label)>,
    range: &RangeInclusive<SegmentId>,
) -> Result<Vec<(Segment, Label)>> {
    let place = |id: &SegmentId| {
        let place = segments.iter().position(|(segment, _)| segment.id == *id);
        place.context("this text is not in the meeting any more")
    };
    let (first, last) = (place(range.start())?, place(range.end())?);
    Ok(segments.drain(first..=last.max(first)).collect())
}

fn span(segments: &[(Segment, Label)]) -> (Duration, Duration) {
    let start = segments.iter().map(|(segment, _)| segment.start).min();
    let end = segments.iter().map(|(segment, _)| segment.end).max();
    (start.unwrap_or_default(), end.unwrap_or_default())
}

impl Style {
    /// The title, the date and the length.
    pub(crate) fn header(self, record: &Record) -> Result<Vec<String>> {
        let title = self.escape(&title(record)?);
        let title = match self.format {
            Format::Plain => title,
            Format::Markdown => format!("# {title}"),
        };
        let length = clock(record.meeting()?.length);
        Ok(vec![title, format!("{}, {length}", date(record))])
    }

    fn said(self, segment: &Segment, label: &Label, labels: &Labels) -> String {
        let mut line = String::new();
        let mut before = Vec::new();
        if self.times {
            before.push(format!("[{}]", clock(segment.start)));
        }
        if self.speakers {
            before.push(format!("{}:", who(segment, label, labels)));
        }
        let before = self.escape(&before.join(" "));
        if !before.is_empty() {
            line = match self.format {
                Format::Plain => format!("{before} "),
                Format::Markdown => format!("**{before}** "),
            };
        }
        // A list, a heading and the like need the start of a line.
        line += &match line.is_empty() {
            true => self.escape_start(&segment.text),
            false => self.escape(&segment.text),
        };
        if segment.unclear {
            line.push(' ');
            line += &self.escape("[unclear]");
        }
        line
    }

    /// In parentheses or in italics, because nobody said it.
    fn note(self, at: Option<Duration>, note: &str) -> String {
        let mut line = String::new();
        if let Some(at) = at.filter(|_| self.times) {
            let _ = write!(line, "[{}] ", clock(at));
        }
        let _ = write!(line, "({note})");
        match self.format {
            Format::Plain => line,
            Format::Markdown => format!("*{}*", self.escape(&line)),
        }
    }

    pub(crate) fn escape(self, text: &str) -> String {
        let text = one_line(text);
        if self.format == Format::Plain {
            return text;
        }
        let mut escaped = String::with_capacity(text.len());
        for c in text.chars() {
            // Whatever starts code, emphasis, a link, HTML, a table, a formula or an extension of
            // some app, but not the marks of ordinary sentences.
            if "\\`*_[]<>#|~&$=+{}^".contains(c) {
                escaped.push('\\');
            }
            escaped.push(c);
        }
        escaped
    }

    /// Also what means something only at the start of a line: "-", ":", "1." and "1)".
    pub(crate) fn escape_start(self, text: &str) -> String {
        let mut text = self.escape(text);
        if self.format == Format::Markdown {
            let number = text.bytes().take_while(u8::is_ascii_digit).count();
            if text[number..].starts_with(['-', ':', '.', ')']) {
                text.insert(number, '\\');
            }
        }
        text
    }
}

/// The speaker as the window shows it. A guess is marked.
fn who(segment: &Segment, label: &Label, labels: &Labels) -> String {
    let mut people = labels.people.iter();
    match people.find(|person| Some(person.id) == label.speaker) {
        Some(person) if label.is_sure() => person.title(),
        Some(person) => format!("{} (guess)", person.title()),
        None if label.echo => "Echo".into(),
        None if !labels.people.is_empty() => "Unknown".into(),
        // Nobody looked for speakers, but this much is known.
        None => match segment.track {
            Track::Microphone => "Microphone".into(),
            Track::System if cfg!(target_os = "macos") => "This Mac".into(),
            Track::System => "This computer".into(),
        },
    }
}

/// Such as 0:07, 12:34 or 1:02:03.
pub(crate) fn clock(time: Duration) -> String {
    let seconds = time.as_secs();
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match hours {
        0 => format!("{minutes}:{seconds:02}"),
        _ => format!("{hours}:{minutes:02}:{seconds:02}"),
    }
}

/// The same in every language, such as 2026-12-31 22:10.
fn date(record: &Record) -> String {
    let time = local_time(record.id());
    let (year, month) = (time.tm_year + 1900, time.tm_mon + 1);
    let (day, hour, minute) = (time.tm_mday, time.tm_hour, time.tm_min);
    format!("{year}-{month:02}-{day:02} {hour:02}:{minute:02}")
}
