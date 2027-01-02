use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use rym::audio::{Clip, Microphone, Source};
use rym::transcribe::{Transcriber, default_model};

use crate::speaker::Speaker;

/// The first words are short, and most start with a consonant that is easy to cut off.
const SENTENCES: [&str; 8] = [
    "Put the budget in the shared folder.",
    "Take the early train on Friday.",
    "Can you check the invoice again?",
    "Do not send the draft yet.",
    "Bill wants to see the contract.",
    "Two people still need a desk.",
    "Please book the small room.",
    "Tell Anna the plan has changed.",
];

struct Way {
    name: &'static str,
    /// How long the press comes before the speech.
    lead: Duration,
    ready: bool,
    lost: Vec<f32>,
    first_words: usize,
}

pub fn run(voice: &str) -> Result<()> {
    let mut transcriber = Transcriber::load(&default_model()?)?;
    let speaker = Speaker::new()?;
    let mut microphone = Microphone::default();
    let mut ways = [
        ("on the press", 0, false),
        ("before it", 0, true),
        ("0.5 s early", 500, true),
    ]
    .map(|(name, lead, ready)| Way {
        name,
        lead: Duration::from_millis(lead),
        ready,
        lost: vec![],
        first_words: 0,
    });
    for sentence in SENTENCES {
        let speech = speak(voice, sentence)?;
        for way in &mut ways {
            let begins = speaker.play(&speech, way.lead)?;
            let press = begins - way.lead;
            sleep(press.saturating_duration_since(Instant::now()));
            let recording = if way.ready {
                microphone.open()?
            } else {
                Microphone::default().open()?
            };
            let length = Duration::from_secs_f32(speech.seconds() + 0.3);
            sleep((begins + length).saturating_duration_since(Instant::now()));
            let clip = recording.finish()?;

            let lost = lost(speech.samples(), clip.samples());
            way.lost.push(lost);
            let text = transcriber.transcribe(&clip)?;
            let kept = first_word(&text) == first_word(sentence);
            way.first_words += usize::from(kept);
            println!("{:<13} {lost:>5.0} ms  {text}", way.name);
        }
    }
    println!("\nspeech begins at the press, median (worst) of what was lost");
    println!("stream         lost ms       first word right");
    for way in &mut ways {
        way.lost.sort_by(f32::total_cmp);
        let (median, worst) = (way.lost[way.lost.len() / 2], way.lost[way.lost.len() - 1]);
        println!(
            "{:<14} {:<13} {}/{}",
            way.name,
            format!("{median:.0} ({worst:.0})"),
            way.first_words,
            way.lost.len()
        );
    }
    Ok(())
}

fn first_word(text: &str) -> String {
    let word = text.split_whitespace().next().unwrap_or_default();
    word.trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
}

/// The sentence, with nothing before the first sound.
fn speak(voice: &str, sentence: &str) -> Result<Clip> {
    let wav = std::env::temp_dir().join(format!("rym-speech-{}.wav", std::process::id()));
    let said = Command::new("say")
        .args(["-v", voice, "--data-format=LEI16@16000", "-o"])
        .arg(&wav)
        .arg(sentence)
        .status()?;
    ensure!(said.success(), "say failed");
    let clip = Clip::from_wav(&wav);
    std::fs::remove_file(&wav)?;
    let clip = clip?;
    let onset = clip.samples().iter().position(|s| s.abs() > 0.01);
    let onset = onset.context("say made no sound")?;
    Clip::from_interleaved(&clip.samples()[onset..], 1, Clip::RATE)
}

/// How many milliseconds of `speech` came before the start of `recorded`: the shift at which they
/// match best. It is negative when the recording began first.
fn lost(speech: &[f32], recorded: &[f32]) -> f32 {
    const PER_MS: isize = Clip::RATE as isize / 1000;
    const WINDOW: usize = Clip::RATE as usize / 2;
    let energy = |samples: &[f32]| samples.iter().map(|s| s * s).sum::<f32>();
    let score = |shift: isize| {
        let (speech, recorded) = match shift {
            0.. => (&speech[shift as usize..], recorded),
            _ => (speech, &recorded[-shift as usize..]),
        };
        let (speech, recorded) = (&speech[..WINDOW], &recorded[..WINDOW]);
        let product: f32 = speech.iter().zip(recorded).map(|(a, b)| a * b).sum();
        product.abs() / (energy(speech) * energy(recorded)).sqrt()
    };
    // Every quarter of a millisecond, from 600 ms early to 200 ms late.
    let best = (-600 * PER_MS..200 * PER_MS)
        .step_by(PER_MS as usize / 4)
        .max_by(|&a, &b| score(a).total_cmp(&score(b)));
    best.unwrap_or_default() as f32 / PER_MS as f32
}
