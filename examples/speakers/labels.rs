//! Labels the parts of the truth as if they were the segments of a perfect transcript.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use rym::archive::SegmentId;
use rym::speakers::{Analysis, Edits, Label, Place, Span, SpeakerId};

use super::score::best_match;

#[derive(Default)]
pub struct Score {
    segments: usize,
    /// With another voice at the same time for most of it, and those of them with a sure label. The
    /// other counts leave them out, because it is not clear whose words a transcript would have.
    overlapped: usize,
    sure: usize,
    /// Each as a sure label and as a guess.
    right: (usize, usize),
    wrong: (usize, usize),
    /// Without a label, and those of them that count as an echo.
    nobody: usize,
    lost: usize,
    /// What the microphone hears of the others, if nobody speaks into it, and how much of it is found.
    echoes: usize,
    found_echoes: usize,
}

impl fmt::Display for Score {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} segments: right {} sure + {} unsure, wrong {} sure + {} unsure, nobody {} ({} as echo) | overlapped {}, {} sure | echoes found {}/{}",
            self.segments,
            self.right.0,
            self.right.1,
            self.wrong.0,
            self.wrong.1,
            self.nobody,
            self.lost,
            self.overlapped,
            self.sure,
            self.found_echoes,
            self.echoes,
        )
    }
}

pub fn score(truth: &Path, result: &Path) -> Result<Score> {
    let analysis: Analysis = serde_json::from_str(&std::fs::read_to_string(result)?)?;
    let truth = std::fs::read_to_string(truth)?;
    let mut segments: Vec<(&str, Span)> = Vec::new();
    for (index, line) in truth.lines().enumerate() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let field = |index: usize| fields.get(index).copied().context("not a line of RTTM");
        let start = Duration::from_secs_f64(field(3)?.parse()?);
        let place = if field(1)? == "here" {
            Place::Here
        } else {
            Place::There
        };
        let span = Span {
            segment: SegmentId(index as u64),
            place,
            start,
            end: start + Duration::from_secs_f64(field(4)?.parse()?),
        };
        // Whisper gives no shorter ones.
        if span.end - span.start >= Duration::from_millis(300) {
            segments.push((field(7)?, span));
        }
    }

    let label = |span: Span| analysis.label(span, &Edits::default());
    let labels: Vec<Label> = segments.iter().map(|(_, span)| label(*span)).collect();
    let names: Vec<&str> = {
        let names = segments.iter().map(|(name, _)| (*name, ()));
        names.collect::<BTreeMap<_, _>>().into_keys().collect()
    };
    let ids: Vec<SpeakerId> = analysis.speakers.iter().map(|speaker| speaker.id).collect();
    let mut shared = vec![vec![0; names.len()]; ids.len()];
    for ((name, _), label) in segments.iter().zip(&labels) {
        if let Some(id) = ids.iter().position(|id| Some(*id) == label.speaker) {
            shared[id][names.iter().position(|other| other == name).unwrap_or(0)] += 1;
        }
    }
    let matches = best_match(&shared, names.len());

    let mut score = Score::default();
    for ((name, span), label) in segments.iter().zip(&labels) {
        let others = segments.iter().filter(|(other, _)| other != name);
        let shared = others.map(|(_, other)| {
            let (start, end) = (span.start.max(other.start), span.end.min(other.end));
            end.saturating_sub(start)
        });
        if shared.sum::<Duration>() > (span.end - span.start) / 2 {
            score.overlapped += 1;
            score.sure += usize::from(label.is_sure());
            continue;
        }
        score.segments += 1;
        let id = ids.iter().position(|id| Some(*id) == label.speaker);
        let count = match id {
            None => {
                score.lost += usize::from(label.echo);
                score.nobody += 1;
                continue;
            }
            Some(id) if matches[id].is_some_and(|index| names[index] == *name) => &mut score.right,
            Some(_) => &mut score.wrong,
        };
        if label.is_sure() {
            count.0 += 1;
        } else {
            count.1 += 1;
        }
    }
    for (_, span) in segments
        .iter()
        .filter(|(_, span)| span.place == Place::There)
    {
        let echo = Span {
            place: Place::Here,
            ..*span
        };
        let user = segments.iter().any(|(_, other)| {
            other.place == Place::Here && other.start < echo.end && other.end > echo.start
        });
        if !user {
            score.echoes += 1;
            score.found_echoes += usize::from(analysis.label(echo, &Edits::default()).echo);
        }
    }
    Ok(score)
}
