//! Synthetic conversations with exact times, and the errors of a speaker analysis against them.
//!
//! ```sh
//! speakers build <script.txt> <folder>       # <script>.microphone.wav, .system.wav, .mix.wav, .rttm, .tsv
//! speakers long <minutes> <folder>           # the same for a random conversation of five voices
//! speakers meeting <meeting.txt> <minutes> <folder>  # the same for a file of tests/fixtures/meetings
//! speakers find <model> <microphone.wav> <system.wav> <result.json>  # - for a track without sound
//! speakers score <truth.rttm> <result.rttm or .json>
//! speakers labels <truth.rttm> <result.json>  # each part of the truth is a segment of a transcript
//! ```
//!
//! The voices are those of `say`. They never cough, laugh, hesitate or move away from the microphone,
//! and each sounds the same all the time, so they are much easier to tell apart than people are.

mod labels;
mod score;
mod script;

use std::path::Path;
use std::time::Instant;

use hound::WavReader;
use rym::audio::Clip;
use rym::speakers::{Analyzer, Network};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["build", file, folder] => {
            let name = Path::new(file).file_stem().unwrap_or_default();
            let lines = script::read(&std::fs::read_to_string(file)?)?;
            script::render(&lines, true, &Path::new(folder).join(name))
        }
        ["long", minutes, folder] => {
            let name = format!("long-{minutes}");
            let lines = script::random(minutes.parse()?);
            script::render(&lines, true, &Path::new(folder).join(name))
        }
        ["meeting", file, minutes, folder] => {
            let name = Path::new(file).file_stem().unwrap_or_default();
            let lines = script::meeting(&std::fs::read_to_string(file)?, minutes.parse()?)?;
            script::render(&lines, false, &Path::new(folder).join(name))
        }
        ["find", model, microphone, system, result] => find(model, [microphone, system], result),
        ["labels", truth, result] => {
            println!("{}", labels::score(Path::new(truth), Path::new(result))?);
            Ok(())
        }
        ["score", truth, result] => {
            println!("{}", score::score(Path::new(truth), Path::new(result))?);
            Ok(())
        }
        _ => anyhow::bail!("usage: see examples/speakers/main.rs"),
    }
}

fn find(model: &str, tracks: [&str; 2], result: &str) -> anyhow::Result<()> {
    let open = |file: &str| -> anyhow::Result<_> {
        let track = (file != "-").then(|| WavReader::open(file)).transpose()?;
        let rate = track.as_ref().map(|track| track.spec().sample_rate);
        anyhow::ensure!(
            rate.is_none_or(|rate| rate == Clip::RATE),
            "{file} is not at 16 kHz"
        );
        Ok(track.into_iter().flat_map(WavReader::into_samples::<i16>))
    };
    let mut tracks = [open(tracks[0])?, open(tracks[1])?];

    let start = Instant::now();
    let network = Network::load(Path::new(model))?;
    let loaded = start.elapsed();
    let mut analyzer = Analyzer::new(&network)?;
    let second = Clip::RATE as usize;
    let mut length = 0;
    // A second at a time, so that this shows how much memory the analysis needs.
    loop {
        let mut parts = [(); 2].map(|()| Vec::with_capacity(second));
        for (part, track) in parts.iter_mut().zip(&mut tracks) {
            for sample in track.take(second) {
                part.push(f32::from(sample?) / 32768.0);
            }
        }
        let [microphone, system] = &mut parts;
        let samples = microphone.len().max(system.len());
        if samples == 0 {
            break;
        }
        microphone.resize(samples, 0.0);
        system.resize(samples, 0.0);
        analyzer.feed(microphone, system);
        length += samples;
    }
    let analysis = analyzer.finish();
    let audio = length as f64 / second as f64;
    println!(
        "{audio:.0} s of audio in {:.1} s, after {loaded:.1?} to load: {} speakers",
        (start.elapsed() - loaded).as_secs_f64(),
        analysis.speakers.len(),
    );
    std::fs::write(result, serde_json::to_string(&analysis)?)?;
    Ok(())
}
