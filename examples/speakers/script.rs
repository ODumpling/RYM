//! Turns a script into sound. Each line is `[mic:]voice[@volume] | start | text`. The start is in
//! seconds after the end of the line before, so a negative one interrupts it.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::thread;

use anyhow::{Context, Result, ensure};
use rym::audio::Clip;

const RATE: usize = Clip::RATE as usize;
/// 10 ms.
const FRAME: usize = RATE / 100;

pub struct Line {
    voice: String,
    /// Spoken into the microphone of this Mac, not heard from it.
    here: bool,
    volume: f32,
    start: f64,
    text: String,
}

pub fn read(script: &str) -> Result<Vec<Line>> {
    let lines = script.lines();
    let lines = lines.filter(|line| !line.trim().is_empty() && !line.starts_with('#'));
    lines
        .map(|line| {
            let mut parts = line.splitn(3, '|').map(str::trim);
            let mut part = || parts.next().with_context(|| format!("incomplete: {line}"));
            let voice = part()?;
            let here = voice.strip_prefix("mic:");
            let voice = here.unwrap_or(voice);
            let (voice, volume) = voice.split_once('@').unwrap_or((voice, "1"));
            Ok(Line {
                voice: voice.into(),
                here: here.is_some(),
                volume: volume.parse()?,
                start: part()?.parse()?,
                text: part()?.into(),
            })
        })
        .collect()
}

/// A conversation of five voices, always the same for the same length. One line in six interrupts.
pub fn random(minutes: usize) -> Vec<Line> {
    const VOICES: [&str; 5] = ["Samantha", "Daniel", "Karen", "Rishi", "Moira"];
    const TEXTS: [&str; 12] = [
        "Let us start with the numbers of last week, because they surprised me a little.",
        "I do not think that is right. We counted the returns twice.",
        "Yes.",
        "Could you say that again? I lost you for a moment.",
        "The new version goes out on Thursday, unless the tests find something else.",
        "That works for me, but the printer team needs one more day to finish their part.",
        "I agree.",
        "Who writes the announcement? Last time nobody did, and the customers heard it from us by phone.",
        "I can do it this afternoon, if somebody sends me the list of changes.",
        "We should also talk about the budget for the second half of the year.",
        "Right, and the office is closed on Monday, so please move the meeting.",
        "One more thing. The heating on the third floor is still broken.",
    ];
    let mut seed = 1u64;
    let mut random = move |below: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize % below
    };
    let mut last = 0;
    // A line and the pause after it take about 4 s.
    (0..minutes * 15)
        .map(|_| {
            last = (last + 1 + random(VOICES.len() - 1)) % VOICES.len();
            let start = match random(6) {
                0 => -0.7,
                1 => 2.0,
                _ => 0.3,
            };
            Line {
                voice: VOICES[last].into(),
                here: false,
                volume: 1.0,
                start,
                text: TEXTS[random(TEXTS.len())].into(),
            }
        })
        .collect()
}

/// The text of a file in `tests/fixtures/meetings` for about this many minutes. The pauses get longer if it is
/// too short, and its end is left out if it is too long. The first who speaks is the one at the microphone.
pub fn meeting(text: &str, minutes: f64) -> Result<Vec<Line>> {
    const VOICES: [&str; 5] = ["Samantha", "Daniel", "Moira", "Rishi", "Tessa"];
    /// What these voices say in a second.
    const WORDS: f64 = 3.3;
    let (_, text) = text.split_once("\n---\n").context("no text")?;
    let words = text.split_whitespace().count() as f64;
    let pause = (minutes * 60.0 - words / WORDS) / text.lines().count() as f64;
    let pause = pause.max(0.5);
    let mut speakers = Vec::new();
    let mut length = 0.0;
    let mut lines = Vec::new();
    for line in text.lines() {
        let (speaker, said) = line.split_once(": ").context("nobody says this")?;
        let said = said.split_once(" {").map_or(said, |(said, _)| said);
        length += pause + said.split_whitespace().count() as f64 / WORDS;
        if length > minutes * 60.0 + 1.0 {
            break;
        }
        // Somebody unknown has the voice of another one.
        let known = speakers.iter().position(|known| *known == speaker);
        let index = known.unwrap_or_else(|| {
            if speaker != "Unknown" {
                speakers.push(speaker);
            }
            speakers.len() - 1
        });
        lines.push(Line {
            voice: VOICES[index].into(),
            here: index == 0,
            volume: 1.0,
            start: pause,
            text: said.into(),
        });
    }
    Ok(lines)
}

/// Writes the two tracks, their sum, who spoke when, and what. With `echo`, the microphone also hears the
/// others from the loudspeakers.
pub fn render(lines: &[Line], echo: bool, to: &Path) -> Result<()> {
    let spoken = say_all(lines, to)?;
    let mut microphone = Vec::new();
    let mut system = Vec::new();
    let mut truth = String::new();
    let mut texts = String::new();
    let mut end = RATE;
    for line in lines {
        let speech = &spoken[&(line.voice.as_str(), line.text.as_str())];
        let start = (end as f64 + line.start * RATE as f64).max(0.0) as usize;
        let track = if line.here {
            &mut microphone
        } else {
            &mut system
        };
        add(track, start, speech, 0.5 * line.volume);
        let side = if line.here { "here" } else { "there" };
        writeln!(
            texts,
            "{:.3}\t{:.3}\t{side}\t{}\t{}",
            seconds(start),
            seconds(start + speech.len()),
            line.voice,
            line.text,
        )?;
        for (from, to) in parts(speech) {
            writeln!(
                truth,
                "SPEAKER {side} 1 {:.3} {:.3} <NA> <NA> {} <NA> <NA>",
                seconds(start + from),
                seconds(to - from),
                line.voice.replace(' ', "_"),
            )?;
        }
        end = start + speech.len();
    }
    let length = end + RATE;
    // Loudspeakers and a room: later, softer, duller and more than once.
    let mut dull = 0.0;
    let heard: Vec<f32> = system
        .iter()
        .map(|sample| {
            dull += 0.35 * (sample - dull);
            dull
        })
        .collect();
    let mut echoed = microphone.clone();
    if echo && !microphone.is_empty() {
        for (delay, volume) in [(0.012, 0.25), (0.031, 0.12), (0.057, 0.07)] {
            add(&mut echoed, (delay * RATE as f64) as usize, &heard, volume);
        }
    }
    let mut mix = system.clone();
    add(&mut mix, 0, &microphone, 1.0);
    let mut noise = 1u32;
    for (name, mut samples) in [("microphone", echoed), ("system", system), ("mix", mix)] {
        samples.resize(length, 0.0);
        let mut wav = hound::WavWriter::create(
            to.with_extension(format!("{name}.wav")),
            hound::WavSpec {
                channels: 1,
                sample_rate: Clip::RATE,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        for sample in samples {
            // A quiet room, at -60 dB.
            noise = noise.wrapping_mul(1664525).wrapping_add(1013904223);
            let hiss = (noise >> 16) as f32 / 65536.0 - 0.5;
            wav.write_sample(((sample + hiss * 0.0035) * 32767.0) as i16)?;
        }
        wav.finalize()?;
    }
    fs::write(to.with_extension("rttm"), truth)?;
    fs::write(to.with_extension("tsv"), texts)?;
    Ok(())
}

fn seconds(samples: usize) -> f64 {
    samples as f64 / RATE as f64
}

fn add(track: &mut Vec<f32>, start: usize, samples: &[f32], volume: f32) {
    if track.len() < start + samples.len() {
        track.resize(start + samples.len(), 0.0);
    }
    for (sum, sample) in track[start..].iter_mut().zip(samples) {
        *sum += sample * volume;
    }
}

/// What is said in any of the lines, by its voice and text.
type Spoken<'a> = HashMap<(&'a str, &'a str), Vec<f32>>;

/// Says several lines at once, because each takes most of a second.
fn say_all<'a>(lines: &'a [Line], to: &Path) -> Result<Spoken<'a>> {
    let lines = lines.iter().map(|line| (&*line.voice, &*line.text));
    let lines: Vec<_> = lines.collect::<HashSet<_>>().into_iter().collect();
    let size = lines.len().div_ceil(6).max(1);
    thread::scope(|scope| {
        let parts = lines.chunks(size).enumerate().map(|(index, part)| {
            let file = to.with_extension(format!("{index}.wav"));
            scope.spawn(move || -> Result<Vec<_>> {
                let said = part
                    .iter()
                    .map(|line| Ok((*line, say(line.0, line.1, &file)?)));
                said.collect()
            })
        });
        let parts: Vec<_> = parts.collect();
        let mut spoken = HashMap::new();
        for part in parts {
            spoken.extend(part.join().expect("no part panics")?);
        }
        Ok(spoken)
    })
}

/// The speech at full scale, without the silence around it.
fn say(voice: &str, text: &str, file: &Path) -> Result<Vec<f32>> {
    let status = Command::new("say")
        .args([
            "-v",
            voice,
            "--file-format=WAVE",
            "--data-format=LEI16@16000",
            "-o",
        ])
        .arg(file)
        .arg(text)
        .status()?;
    ensure!(status.success(), "say has no voice {voice}");
    let clip = Clip::from_wav(file)?;
    fs::remove_file(file)?;
    let peak = clip
        .samples()
        .iter()
        .fold(0f32, |peak, s| peak.max(s.abs()));
    let speech: Vec<f32> = clip.samples().iter().map(|s| s / peak).collect();
    let parts = parts(&speech);
    let (first, last) = (parts.first(), parts.last());
    let (first, last) = first
        .zip(last)
        .with_context(|| format!("{voice} was silent"))?;
    Ok(speech[first.0..last.1].to_vec())
}

/// Where the voice is, with pauses of 0.3 s and more left out.
fn parts(speech: &[f32]) -> Vec<(usize, usize)> {
    let mut parts: Vec<(usize, usize)> = Vec::new();
    for (index, frame) in speech.chunks(FRAME).enumerate() {
        let power = frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32;
        // -45 dB
        if power < 3e-5 {
            continue;
        }
        let (from, to) = (index * FRAME, index * FRAME + frame.len());
        match parts.last_mut() {
            Some(last) if from - last.1 < 30 * FRAME => last.1 = to,
            _ => parts.push((from, to)),
        }
    }
    parts
}
