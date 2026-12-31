//! Compares live text with a transcription of the complete clip.
//!
//! `live <model> <pace> <wav>...`. The words spoken in `a.wav` are in `a.txt`. The audio arrives in
//! real time by a clock that only moves with it and with the work of the decoder, so silence takes no
//! time. `pace` is the least time in seconds between two readings. With 0, there is only the
//! transcription of the complete clip, to compare the memory under `/usr/bin/time -l`.

use std::path::Path;
use std::time::{Duration, Instant};

use rym::audio::Clip;
use rym::live::{Live, Segment};
use rym::transcribe::{Reading, Transcriber};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [model, pace, wavs @ ..] = args.as_slice() else {
        anyhow::bail!("usage: live <model> <pace> <wav>...");
    };
    let pace = Duration::from_secs_f32(pace.parse()?);
    let mut transcriber = Transcriber::load(model.as_ref())?;
    for wav in wavs {
        let clip = Clip::from_wav(wav.as_ref())?;
        let spoken = words(&std::fs::read_to_string(
            Path::new(wav).with_extension("txt"),
        )?);
        let name = Path::new(wav).file_stem().unwrap().to_string_lossy();
        println!("{name}, {:.1} s, {} words", clip.seconds(), spoken.len());

        let started = Instant::now();
        let batch = transcriber.transcribe(&clip)?;
        let batch_took = started.elapsed();
        println!(
            "  batch  {:>2} wrong  {:.2} s after the end",
            wrong(&spoken, &words(&batch)),
            batch_took.as_secs_f32(),
        );

        if pace.is_zero() {
            continue;
        }
        let live = follow(&mut transcriber, &clip, pace)?;
        println!(
            "  live   {:>2} wrong  {:.2} s after the end  first text after {:.1} s  \
             {} + {} readings  longest {:.2} s  busy {:.0}%",
            wrong(&spoken, &words(&live.text)),
            live.last.as_secs_f32(),
            live.first.unwrap_or_default().as_secs_f32(),
            live.readings[0],
            live.readings[1],
            live.longest.as_secs_f32(),
            100.0 * live.busy.as_secs_f32() / clip.seconds(),
        );
        // The preview must not change the text that is pasted.
        anyhow::ensure!(
            transcriber.transcribe(&clip)? == batch,
            "another batch text"
        );
        if std::env::var_os("RYM_SHOW").is_some() {
            println!("  {batch}\n  {}", live.text);
        }
    }
    Ok(())
}

#[derive(Default)]
struct Followed {
    text: String,
    first: Option<Duration>,
    /// Provisional and stable.
    readings: [usize; 2],
    longest: Duration,
    busy: Duration,
    /// How long the last window took.
    last: Duration,
}

fn follow(transcriber: &mut Transcriber, clip: &Clip, pace: Duration) -> anyhow::Result<Followed> {
    let mut followed = Followed::default();
    let mut live = Live::default();
    let mut clock = Duration::ZERO;
    let mut fed = 0;
    let mut text = Vec::new();
    while fed < clip.samples().len() {
        clock += pace;
        let heard = (clock.as_secs_f64() * f64::from(Clip::RATE)) as usize;
        let heard = heard.min(clip.samples().len());
        let mut took = Duration::ZERO;
        let at = Duration::from_secs_f64(fed as f64 / f64::from(Clip::RATE));
        let samples = &clip.samples()[fed..heard];
        let update = live.feed(at, samples, |samples| {
            followed.read(transcriber, &mut took, samples, Reading::Stable)
        })?;
        text.extend(update.stable);
        let provisional = live.provisional(|samples| {
            followed.read(transcriber, &mut took, samples, Reading::Provisional)
        })?;
        fed = heard;
        clock += took;
        if !text.is_empty() || !provisional.is_empty() {
            followed.first.get_or_insert(clock);
        }
    }
    let mut took = Duration::ZERO;
    let update =
        live.finish(|samples| followed.read(transcriber, &mut took, samples, Reading::Stable))?;
    followed.last = took;
    text.extend(update.stable);
    let in_order = text.windows(2).all(|pair| pair[0].end <= pair[1].start);
    anyhow::ensure!(in_order, "segments overlap");
    let text: Vec<String> = text.into_iter().map(|segment| segment.text).collect();
    followed.text = text.join(" ");
    Ok(followed)
}

impl Followed {
    fn read(
        &mut self,
        transcriber: &mut Transcriber,
        took: &mut Duration,
        samples: &[f32],
        reading: Reading,
    ) -> anyhow::Result<Vec<Segment>> {
        let started = Instant::now();
        let segments = transcriber.read(samples, reading, &|| false)?;
        let elapsed = started.elapsed();
        self.readings[usize::from(reading == Reading::Stable)] += 1;
        self.longest = self.longest.max(elapsed);
        self.busy += elapsed;
        *took += elapsed;
        Ok(segments)
    }
}

fn words(text: &str) -> Vec<String> {
    let words = text.split(|c: char| c.is_whitespace() || c == '-');
    let words = words.map(|word| {
        word.chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    });
    words
        .filter(|word| !word.is_empty())
        .map(|word| word.to_lowercase())
        .collect()
}

/// Words that are missing, added or different.
fn wrong(spoken: &[String], heard: &[String]) -> usize {
    let mut row: Vec<usize> = (0..=heard.len()).collect();
    for (i, spoken) in spoken.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, heard) in heard.iter().enumerate() {
            let replaced = diagonal + usize::from(spoken != heard);
            diagonal = row[j + 1];
            row[j + 1] = replaced.min(diagonal + 1).min(row[j] + 1);
        }
    }
    row[heard.len()]
}
