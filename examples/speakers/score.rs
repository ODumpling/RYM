//! Compares two lists of who spoke when, as `pyannote.metrics` and `dscore` do without a collar.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use rym::speakers::Analysis;

/// In frames of 10 ms, except the turns.
#[derive(Default)]
pub struct Score {
    speech: usize,
    missed: usize,
    invented: usize,
    confused: usize,
    speakers: (usize, usize),
    /// Parts of the truth with at least half a second of only this speaker, and those of them where
    /// that time has mostly another label or none.
    turns: usize,
    wrong_turns: usize,
    /// Time with one speaker in the truth, and the part of it with only a wrong label.
    alone: usize,
    alone_wrong: usize,
}

impl fmt::Display for Score {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let percent = |part: usize, all: usize| part as f64 * 100.0 / all.max(1) as f64;
        let errors = self.missed + self.invented + self.confused;
        write!(
            f,
            "DER {:5.1}%  missed {:4.1}%  invented {:4.1}%  confused {:4.1}%  | one speaker, wrong label {:4.1}%  | turns wrong {}/{}  | speakers {} of {}",
            percent(errors, self.speech),
            percent(self.missed, self.speech),
            percent(self.invented, self.speech),
            percent(self.confused, self.speech),
            percent(self.alone_wrong, self.alone),
            self.wrong_turns,
            self.turns,
            self.speakers.1,
            self.speakers.0,
        )
    }
}

/// The parts of each speaker, as frames.
type Turns = BTreeMap<String, Vec<(usize, usize)>>;

fn read(path: &Path) -> Result<Turns> {
    let mut turns = Turns::new();
    let text = std::fs::read_to_string(path).with_context(|| path.display().to_string())?;
    if path.extension().is_some_and(|end| end == "json") {
        for turn in serde_json::from_str::<Analysis>(&text)?.turns {
            let frame = |time: Duration| time.as_millis() as usize / 10;
            let speaker = turns.entry(turn.speaker.0.to_string()).or_default();
            speaker.push((frame(turn.start), frame(turn.end)));
        }
        return Ok(turns);
    }
    for line in text.lines().filter(|line| line.starts_with("SPEAKER")) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        ensure!(fields.len() > 7, "not a line of RTTM: {line}");
        let start: f64 = fields[3].parse()?;
        let end = start + fields[4].parse::<f64>()?;
        let frame = |time: f64| (time * 100.0).round() as usize;
        let speaker = turns.entry(fields[7].into()).or_default();
        speaker.push((frame(start), frame(end)));
    }
    Ok(turns)
}

/// For each frame, the speakers as bits.
fn frames(turns: &Turns, length: usize) -> Vec<u64> {
    let mut frames = vec![0; length];
    for (speaker, turns) in turns.values().enumerate() {
        for &(start, end) in turns {
            frames[start..end]
                .iter_mut()
                .for_each(|frame| *frame |= 1 << speaker);
        }
    }
    frames
}

pub fn score(truth: &Path, result: &Path) -> Result<Score> {
    let (truth, result) = (read(truth)?, read(result)?);
    ensure!(truth.len() <= 16 && result.len() <= 64, "too many speakers");
    let ends = truth.values().chain(result.values()).flatten();
    let length = ends.map(|turn| turn.1).max().unwrap_or(0);
    let (is, said) = (frames(&truth, length), frames(&result, length));

    let mut shared = vec![vec![0usize; truth.len()]; result.len()];
    for (is, said) in is.iter().zip(&said) {
        for (label, shared) in shared.iter_mut().enumerate() {
            for (speaker, shared) in shared.iter_mut().enumerate() {
                *shared += usize::from(is >> speaker & 1 == 1 && said >> label & 1 == 1);
            }
        }
    }
    let speaker_of = best_match(&shared, truth.len());
    let right = |said: u64| {
        let labels = speaker_of.iter().enumerate();
        let labels = labels.filter(|(label, _)| said >> label & 1 == 1);
        labels
            .filter_map(|(_, speaker)| *speaker)
            .fold(0u64, |bits, speaker| bits | 1 << speaker)
    };

    let mut score = Score {
        speakers: (truth.len(), result.len()),
        ..Score::default()
    };
    for (&is, &said) in is.iter().zip(&said) {
        let (there, found) = (is.count_ones() as usize, said.count_ones() as usize);
        let correct = (is & right(said)).count_ones() as usize;
        score.speech += there;
        score.missed += there.saturating_sub(found);
        score.invented += found.saturating_sub(there);
        score.confused += there.min(found) - correct;
        if there == 1 {
            score.alone += 1;
            score.alone_wrong += usize::from(found > 0 && correct == 0);
        }
    }
    for (speaker, turns) in truth.values().enumerate() {
        let own = speaker_of.iter().position(|of| *of == Some(speaker));
        for &(start, end) in turns {
            let alone = (start..end).filter(|&frame| is[frame] == 1 << speaker);
            let said: Vec<u64> = alone.map(|frame| said[frame]).collect();
            if said.len() < 50 {
                continue;
            }
            let time = |label: usize| said.iter().filter(|said| *said >> label & 1 == 1).count();
            let own = own.map_or(0, time);
            let most = (0..result.len()).map(time).max().unwrap_or(0);
            score.turns += 1;
            score.wrong_turns += usize::from(own == 0 || own < most);
        }
    }
    Ok(score)
}

/// The speaker of each label, so that together they share the most time.
pub fn best_match(shared: &[Vec<usize>], speakers: usize) -> Vec<Option<usize>> {
    // The best sum for each set of speakers that are taken, and who the labels so far are then.
    let mut best: BTreeMap<u32, (usize, Vec<Option<usize>>)> = BTreeMap::new();
    best.insert(0, (0, Vec::new()));
    for shared in shared {
        let mut next: BTreeMap<u32, (usize, Vec<Option<usize>>)> = BTreeMap::new();
        for (taken, (sum, labels)) in best {
            let free = (0..speakers).filter(|speaker| taken >> speaker & 1 == 0);
            for speaker in free.map(Some).chain([None]) {
                let taken = speaker.map_or(taken, |speaker| taken | 1 << speaker);
                let sum = sum + speaker.map_or(0, |speaker| shared[speaker]);
                if next.get(&taken).is_none_or(|(other, _)| *other < sum) {
                    let labels = labels.iter().copied().chain([speaker]).collect();
                    next.insert(taken, (sum, labels));
                }
            }
        }
        best = next;
    }
    let best = best.into_values().max_by_key(|(sum, _)| *sum);
    best.map(|(_, labels)| labels).unwrap_or_default()
}
