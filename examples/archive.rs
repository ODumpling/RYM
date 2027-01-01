//! A meeting from two WAV files, saved and transcribed as in the app, but without a microphone or a
//! window and faster than real time.
//!
//! ```text
//! archive record <folder> <model> <speed> <microphone.wav> <system.wav>
//! archive resume <folder> <model>
//! archive speakers <folder> <speaker model>
//! archive show <folder>
//! ```
//!
//! The WAV files need one channel of 16-bit samples at 16 kHz. The process can be killed at any time.
//! `resume` then finishes what is there. `resume` and `speakers` take the newest meeting.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use hound::{SampleFormat, WavReader, WavSpec};
use rym::archive::{Archive, Ended, Heard, Record, Recorder, Segment, Step, Transcript};
use rym::audio::Clip;
use rym::meeting::{Buffer, Event, HostTime, Track};
use rym::speakers::{self, Found, Network};
use rym::speech::Detector;
use rym::transcribe::{Reading, Transcriber};

const BUFFER: usize = 1600;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["record", folder, model, speed, microphone, system] => {
            let record = Archive::new(folder.into()).create()?;
            let archive = Archive::new(folder.into());
            let id = record.id();
            let speed: f64 = speed.parse()?;
            let tracks = [
                (Track::Microphone, open(microphone)?),
                (Track::System, open(system)?),
            ];
            let recorder = thread::spawn(move || play(record, speed, tracks));
            finish(archive.open(id)?, model.as_ref())?;
            recorder.join().expect("the recorder does not panic")
        }
        ["resume", folder, model] => {
            let archive = Archive::new(folder.into());
            println!("interrupted: {}", archive.recover()?.len());
            let record = newest(&archive)?;
            record.resume()?;
            finish(record, model.as_ref())
        }
        ["speakers", folder, model] => {
            let record = newest(&Archive::new(folder.into()))?;
            let started = Instant::now();
            let network = Network::load(model.as_ref())?;
            let (mut asked, mut longest) = (Instant::now(), Duration::ZERO);
            let found = speakers::find(&record, &network, &mut |_| {
                longest = longest.max(asked.elapsed());
                asked = Instant::now();
                true
            })?;
            longest = longest.max(asked.elapsed());
            if let Some(analysis) = found {
                Found::save(&record, analysis)?;
            }
            println!(
                "found the speakers in {:.1?}, at most {longest:.1?} without a chance to stop",
                started.elapsed(),
            );
            Ok(())
        }
        ["show", folder] => {
            let archive = Archive::new(folder.into());
            for meeting in archive.list()? {
                println!("# {meeting:?}");
                let record = archive.open(meeting.id)?;
                for missing in record.missing()? {
                    println!("# {missing:?}");
                }
                for (segment, label) in speakers::labels(&record)?.segments {
                    let (start, end) = (segment.start.as_secs_f64(), segment.end.as_secs_f64());
                    let (id, track, text) = (segment.id.0, segment.track, segment.text);
                    let doubt = if segment.unclear { "unclear" } else { "" };
                    let guess = if label.is_sure() { "" } else { "?" };
                    let speaker = match label.speaker {
                        Some(speaker) => format!("{speaker}{guess}"),
                        None if label.echo => "echo".into(),
                        None => "nobody".into(),
                    };
                    println!("{id}\t{track:?}\t{start:.2}\t{end:.2}\t{doubt}\t{speaker}\t{text}");
                }
            }
            Ok(())
        }
        _ => bail!("see the top of examples/archive.rs"),
    }
}

fn newest(archive: &Archive) -> Result<Record> {
    let meeting = archive.list()?.into_iter().next();
    archive.open(meeting.context("no meeting")?.id)
}

type Wav = WavReader<BufReader<File>>;

fn open(wav: &str) -> Result<Wav> {
    let wav = WavReader::open(wav).with_context(|| format!("cannot open {wav}"))?;
    let expected = WavSpec {
        channels: 1,
        sample_rate: Clip::RATE,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    ensure!(
        wav.spec() == expected,
        "{:?} is not {expected:?}",
        wav.spec()
    );
    Ok(wav)
}

/// Records both files, this much faster than real time. Reads them bit by bit, so that the memory of
/// the process is that of a real meeting.
fn play(record: Record, speed: f64, mut tracks: [(Track, Wav); 2]) -> Result<()> {
    let start = HostTime::now();
    let mut recorder = Recorder::new(record, start);
    let longest = tracks.iter().map(|(_, wav)| wav.duration()).max();
    let longest = longest.unwrap_or(0) as usize;
    let time = |sample: usize| Duration::from_secs_f64(sample as f64 / f64::from(Clip::RATE));
    let started = Instant::now();
    for first in (0..longest).step_by(BUFFER) {
        for (track, wav) in &mut tracks {
            let samples = wav.samples::<i16>().take(BUFFER);
            let samples = samples.map(|sample| Ok(f32::from(sample?) / 32768.0));
            let samples: Vec<f32> = samples.collect::<Result<_>>()?;
            if !samples.is_empty() {
                recorder.on(&Event::Audio(Buffer {
                    track: *track,
                    at: start + time(first),
                    samples,
                }))?;
            }
        }
        thread::sleep(time(first).div_f64(speed).saturating_sub(started.elapsed()));
    }
    recorder.end(start + time(longest), Ended::Stopped)?;
    println!("recorded {:?} in {:.1?}", time(longest), started.elapsed());
    Ok(())
}

fn finish(record: Record, model: &Path) -> Result<()> {
    let mut transcriber = Transcriber::load(model)?;
    let mut detector = Detector::load()?;
    let mut read = |samples: &[f32]| {
        let is_clear = detector.hears_speech(samples)?;
        let segments = transcriber.read(samples, Reading::Everything, &|| false)?;
        Ok(Some(Heard { segments, is_clear }))
    };
    let mut transcript = Transcript::new(record);
    let started = Instant::now();
    let mut behind = Duration::ZERO;
    loop {
        match transcript.step(&mut read)? {
            Step::Waiting => thread::sleep(Duration::from_millis(100)),
            Step::Finished => break,
            Step::Read | Step::Stopped => {
                let meeting = transcript.record().meeting()?;
                behind = behind.max(meeting.length.saturating_sub(meeting.settled));
            }
        }
    }
    transcript.retry(&mut read)?;
    let record = transcript.record();
    record.finish(true)?;
    println!(
        "transcribed {:.1?} in {:.1?}, at most {behind:.1?} behind, {} segments, {} missing",
        record.meeting()?.length,
        started.elapsed(),
        record.segments()?.len(),
        record.missing()?.len(),
    );
    println!("{} repeats", repeats(&record.segments()?));
    Ok(())
}

/// How many segments have the last words of the one before them, in less time than anybody needs to
/// say them. Whisper does that if its encoder is too short.
fn repeats(segments: &[Segment]) -> usize {
    let words = |text: &str| -> Vec<String> {
        let words = text.split(|c: char| !c.is_alphanumeric());
        words
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let of = |track| segments.iter().filter(move |one| one.track == track);
    let repeat = |(one, next): &(&Segment, &Segment)| {
        let (before, again) = (words(&one.text), words(&next.text));
        let said = Duration::from_millis(100) * again.len() as u32;
        !again.is_empty() && next.end - next.start < said && before.ends_with(&again)
    };
    let count = |track| of(track).zip(of(track).skip(1)).filter(repeat).count();
    count(Track::Microphone) + count(Track::System)
}
