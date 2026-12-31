use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use rym::audio::{Microphone, Source};

use crate::core_audio;
use crate::timed::Log;

const HOLD: Duration = Duration::from_millis(300);

struct Press {
    build: Duration,
    start: Duration,
    /// Until the first samples reached the app.
    arrived: Duration,
    /// Until the first moment that is in the recording. What was said before is lost.
    heard: Duration,
}

pub fn run(rounds: usize, idle: f32) -> Result<()> {
    let log = Log::default();
    let mut ready = Microphone::new(log.host());
    // The first take of a process also loads the audio frameworks.
    press(&log, || ready.open())?;

    let (mut on_press, mut before_press) = (vec![], vec![]);
    for _ in 0..rounds {
        sleep(Duration::from_secs_f32(idle));
        // A new `Microphone` has no earlier stream to use, so this take builds one.
        on_press.push(press(&log, || Microphone::new(log.host()).open())?);
        sleep(Duration::from_secs_f32(idle));
        before_press.push(press(&log, || ready.open())?);
    }
    println!("{rounds} presses each, {idle} s idle before each, median (worst) in ms");
    println!("stream         built    start         first samples  first sound kept");
    report("on the press", &on_press);
    report("before it", &before_press);
    println!("microphone off before every press and after every take");
    Ok(())
}

fn press(
    log: &Log,
    open: impl FnOnce() -> Result<Box<dyn rym::audio::Recording>>,
) -> Result<Press> {
    ensure!(!core_audio::this_process_records()?, "recording while idle");
    ensure!(
        !core_audio::input_runs_anywhere()?,
        "another app is using the microphone"
    );
    log.take();
    let pressed = Instant::now();
    let recording = open()?;
    sleep(HOLD);
    ensure!(core_audio::this_process_records()?, "not recording");
    let clip = recording.finish()?;
    ensure!(!core_audio::this_process_records()?, "still recording");

    let times = log.take();
    let first = times.first.context("the microphone sent no audio")?;
    ensure!(!clip.samples().is_empty(), "the clip is empty");
    Ok(Press {
        build: times.builds.iter().sum(),
        start: times.start,
        arrived: first.arrived - pressed,
        heard: first.heard.saturating_duration_since(pressed),
    })
}

fn report(name: &str, presses: &[Press]) {
    let column = |time: fn(&Press) -> Duration| {
        let mut times: Vec<_> = presses.iter().map(time).collect();
        times.sort();
        let ms = |time: Duration| time.as_secs_f32() * 1000.0;
        let (median, worst) = (times[times.len() / 2], times[times.len() - 1]);
        format!("{:.0} ({:.0})", ms(median), ms(worst))
    };
    println!(
        "{name:<14} {:<8} {:<13} {:<14} {}",
        column(|press| press.build),
        column(|press| press.start),
        column(|press| press.arrived),
        column(|press| press.heard),
    );
}
