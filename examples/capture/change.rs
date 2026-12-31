use std::f32::consts::TAU;
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use objc2_core_audio::AudioObjectID;
use rym::audio::{Clip, Microphone, Recording, Source};

use crate::core_audio;
use crate::speaker::Speaker;
use crate::timed::Log;

const TONE_HZ: f32 = 1_000.0;

pub fn run() -> Result<()> {
    let log = Log::default();
    let mut microphone = Microphone::new(log.host());
    let settings = Settings::read()?;
    let mut take = |what: &str, builds: usize| -> Result<()> {
        log.take();
        let (seconds, clip) = record(microphone.open()?)?;
        check_length(what, seconds, &clip)?;
        let built = log.take().builds.len();
        ensure!(
            built == builds,
            "{what}: built {built} streams, not {builds}"
        );
        println!("ok  {what}: {:.2} s of {seconds:.2} s", clip.seconds());
        Ok(())
    };
    take("first take", 0)?;
    take("second take, same stream", 0)?;

    let second = core_audio::create_second_input(settings.input)?;
    settle();
    core_audio::set_default_input(second.0)?;
    settle();
    take("default input changed between takes", 1)?;
    take("next take on the new input", 0)?;
    drop(second);
    settle();
    core_audio::set_default_input(settings.input)?;
    settle();
    take("input removed between takes", 1)?;

    let other_rate = if settings.rate == 48_000.0 {
        44_100.0
    } else {
        48_000.0
    };
    core_audio::set_sample_rate(settings.input, other_rate)?;
    settle();
    take("sample rate changed between takes", 1)?;
    core_audio::set_sample_rate(settings.input, settings.rate)?;
    settle();
    take("sample rate changed back", 1)?;

    let second = core_audio::create_second_input(settings.input)?;
    settle();
    let recording = microphone.open()?;
    let began = Instant::now();
    core_audio::set_default_input(second.0)?;
    settle();
    let seconds = began.elapsed().as_secs_f32();
    let clip = recording.finish()?;
    let what = "default input changed during a take";
    check_length(what, seconds, &clip)?;
    println!("ok  {what}: {:.2} s of {seconds:.2} s", clip.seconds());
    let input = settings.input;
    // Such a take must fail, or hold everything that was said until the release.
    let mut broken = |what: &str, wait: u64, change: Box<dyn FnOnce() -> Result<()>>| {
        let recording = microphone.open()?;
        let began = Instant::now();
        sleep(Duration::from_millis(400));
        change()?;
        sleep(Duration::from_millis(wait));
        let seconds = began.elapsed().as_secs_f32();
        match recording.finish() {
            Err(error) => println!("ok  {what}, {wait} ms before the end: {error:#}"),
            Ok(clip) => {
                check_length(what, seconds, &clip)?;
                println!("ok  {what}, {wait} ms before the end: nothing lost");
            }
        }
        ensure!(
            !core_audio::this_process_records()?,
            "{what}: still recording"
        );
        settle();
        core_audio::set_sample_rate(settings.input, settings.rate)?;
        core_audio::set_default_input(settings.input)?;
        settle();
        let (seconds, clip) = record(microphone.open()?)?;
        check_length(what, seconds, &clip)?;
        println!(
            "ok  the take after it: {:.2} s of {seconds:.2} s",
            clip.seconds()
        );
        anyhow::Ok(())
    };
    broken(
        "input removed during a take",
        50,
        Box::new(move || {
            drop(second);
            Ok(())
        }),
    )?;
    for wait in [50, 400] {
        broken(
            "sample rate changed during a take",
            wait,
            Box::new(move || core_audio::set_sample_rate(input, other_rate)),
        )?;
    }
    drop(settings);
    settle();

    separate_takes(&mut microphone)?;
    let recording = microphone.open()?;
    ensure!(core_audio::this_process_records()?, "not recording");
    drop(recording);
    ensure!(
        !core_audio::this_process_records()?,
        "a dropped take still records"
    );
    println!("ok  a dropped take releases the microphone");
    Ok(())
}

/// A tone sounds during the first take and after it, then stops. The second take must not hear it.
fn separate_takes(microphone: &mut Microphone) -> Result<()> {
    let tone = |seconds: f32| {
        let samples: Vec<f32> = (0..(seconds * Clip::RATE as f32) as usize)
            .map(|i| 0.5 * (TAU * TONE_HZ * i as f32 / Clip::RATE as f32).sin())
            .collect();
        Clip::from_interleaved(&samples, 1, Clip::RATE)
    };
    let speaker = Speaker::new()?;
    let sounds = speaker.play(&tone(1.0)?, Duration::ZERO)?;
    sleep(sounds.saturating_duration_since(Instant::now()));
    let (_, during) = record(microphone.open()?)?;
    let silent = sounds + Duration::from_millis(1_300);
    sleep(silent.saturating_duration_since(Instant::now()));
    let (_, after) = record(microphone.open()?)?;

    // The start of a take is where the end of the one before it would show up.
    let start = |clip: &Clip| level(&clip.samples()[..Clip::RATE as usize / 20]);
    let loud = level(&during.samples()[Clip::RATE as usize / 5..]);
    let fraction = start(&after) / loud;
    println!(
        "    tone in the first take {loud:.4}, at the start of the next {:.4}",
        start(&after)
    );
    ensure!(loud > 0.002, "the microphone did not hear the speakers");
    ensure!(
        fraction < 0.05,
        "a take holds the sound of the one before it"
    );
    println!("ok  a take holds nothing from the one before it");
    Ok(())
}

/// The amplitude of the tone in `samples`.
fn level(samples: &[f32]) -> f32 {
    let (mut re, mut im) = (0.0, 0.0);
    for (i, sample) in samples.iter().enumerate() {
        let phase = TAU * TONE_HZ * i as f32 / Clip::RATE as f32;
        re += sample * phase.cos();
        im += sample * phase.sin();
    }
    2.0 * f32::hypot(re, im) / samples.len() as f32
}

fn record(recording: Box<dyn Recording>) -> Result<(f32, Clip)> {
    let began = Instant::now();
    sleep(Duration::from_millis(500));
    let seconds = began.elapsed().as_secs_f32();
    Ok((seconds, recording.finish()?))
}

/// A clip read at the wrong rate, or with another take in it, has the wrong length.
fn check_length(what: &str, seconds: f32, clip: &Clip) -> Result<()> {
    let difference = clip.seconds() - seconds;
    ensure!(
        difference.abs() < 0.04,
        "{what}: a {:.3} s clip of a {seconds:.3} s take",
        clip.seconds()
    );
    Ok(())
}

/// Core Audio reports changes a little later.
fn settle() {
    sleep(Duration::from_millis(400));
}

/// The user's settings. Dropping this restores them.
struct Settings {
    input: AudioObjectID,
    rate: f64,
}

impl Settings {
    fn read() -> Result<Self> {
        let input = core_audio::default_input()?;
        let rate = core_audio::sample_rate(input)?;
        Ok(Self { input, rate })
    }
}

impl Drop for Settings {
    fn drop(&mut self) {
        for restored in [
            core_audio::set_sample_rate(self.input, self.rate),
            core_audio::set_default_input(self.input),
        ] {
            if let Err(error) = restored {
                eprintln!("cannot restore the default input: {error:#}");
            }
        }
    }
}
