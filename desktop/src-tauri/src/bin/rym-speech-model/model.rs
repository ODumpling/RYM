//! Loads one model and turns speech into text with it.

use std::path::Path;
use std::time::Duration;

use transcribe_cpp::{CancelToken, Error, RunOptions, Session, TimestampKind, Word};

use crate::protocol::{Problem, Segment};

const RATE: usize = 16_000;

/// Silence before and after the samples. Parakeet often hears nothing at all in one or two seconds of
/// speech without it, such as in a short dictation that ends with a word.
const MARGIN: Duration = Duration::from_millis(250);

/// The models invent more words for a shorter clip. The same as for Whisper.
const MIN_SAMPLES: usize = RATE * 11 / 10;

pub struct Model {
    session: Session,
    /// The finest times that it can give. [`TimestampKind::None`] if it does not know any for words.
    times: TimestampKind,
}

impl Model {
    /// The model stays until the process ends. Setting `cancel` ends a `read`.
    pub fn load(path: &Path, cancel: &CancelToken) -> Result<Self, Problem> {
        let unusable = |error| match error {
            Error::OutOfMemory(_) => Problem::OutOfMemory,
            _ => Problem::Unusable,
        };
        let model = transcribe_cpp::Model::load(path).map_err(unusable)?;
        let times = match model.capabilities().map_err(unusable)?.max_timestamp_kind {
            TimestampKind::Word | TimestampKind::Token => TimestampKind::Word,
            // The times of a segment say nothing, because a clip is only one.
            _ => TimestampKind::None,
        };
        let mut session = model.session().map_err(unusable)?;
        session.set_cancel_token(cancel);
        let mut model = Self { session, times };
        // Shows that it works, and compiles the GPU code.
        model.read(&[], true)?;
        Ok(model)
    }

    /// Returns the sentences with their times, if the model knows `times` and the caller wants them. Else
    /// all of the text is one segment.
    pub fn read(&mut self, samples: &[f32], times: bool) -> Result<Vec<Segment>, Problem> {
        let margin = [0.0; RATE * MARGIN.as_millis() as usize / 1000];
        let length = Duration::from_secs_f64(samples.len() as f64 / RATE as f64);
        let mut samples = [&margin, samples, &margin].concat();
        samples.resize(samples.len().max(MIN_SAMPLES), 0.0);
        let options = RunOptions {
            language: Some("en".into()),
            timestamps: if times {
                self.times
            } else {
                TimestampKind::None
            },
            ..Default::default()
        };
        let heard = match self.session.run(&samples, &options) {
            Ok(heard) => heard,
            // It has all but the repetitions.
            Err(Error::OutputRepetition {
                partial: Some(heard),
                ..
            }) => *heard,
            Err(Error::OutputTruncated { .. }) => return Err(Problem::Endless),
            Err(Error::Aborted { .. }) => return Err(Problem::Cancelled),
            Err(Error::OutOfMemory(_)) => return Err(Problem::OutOfMemory),
            Err(_) => return Err(Problem::Failed),
        };
        let mut segments = if heard.words.is_empty() {
            vec![Segment {
                start: Duration::ZERO,
                end: length,
                text: heard.text.trim().into(),
            }]
        } else {
            sentences(&heard.words)
        };
        segments.retain(|segment| segment.text.contains(char::is_alphanumeric));
        Ok(segments)
    }
}

/// Takes the times with the margin, and returns them without it.
fn sentences(words: &[Word]) -> Vec<Segment> {
    let time = |ms: i64| Duration::from_millis(ms.max(0) as u64).saturating_sub(MARGIN);
    let is_last = |word: &Word| {
        let word = word.text.trim_end_matches(['"', '”', '\'', '’', ')']);
        word.ends_with(['.', '?', '!'])
    };
    let sentences = words.split_inclusive(is_last);
    let segment = |words: &[Word]| {
        let text: Vec<_> = words.iter().map(|word| word.text.trim()).collect();
        Segment {
            start: time(words[0].t0_ms),
            end: time(words[words.len() - 1].t1_ms),
            text: text.join(" "),
        }
    };
    sentences.map(segment).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sentence_ends_with_its_last_word() {
        let words = [
            ("He", 200, 450),
            ("paid", 450, 650),
            ("3.50.", 650, 1150),
            ("“Really?”", 1450, 1750),
            ("she", 1750, 1850),
            ("asked", 1850, 2250),
        ];
        let words = words.map(|(text, t0_ms, t1_ms)| Word {
            t0_ms,
            t1_ms,
            text: text.into(),
            ..Default::default()
        });
        let found = sentences(&words).into_iter().map(|segment| {
            let Segment { start, end, text } = segment;
            (text, start.as_millis(), end.as_millis())
        });
        let expected = [
            ("He paid 3.50.", 0, 900),
            ("“Really?”", 1200, 1500),
            ("she asked", 1500, 2000),
        ];
        let expected = expected.map(|(text, start, end)| (text.to_owned(), start, end));
        assert_eq!(found.collect::<Vec<_>>(), expected);
    }
}
