use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use anyhow::{Result, bail, ensure};
use clap::{Parser, Subcommand};
use core_foundation::runloop::{
    CFRunLoop, CFRunLoopTimer, CFRunLoopTimerRef, kCFRunLoopDefaultMode,
};
use rym::audio::{self, Clip, Microphone, Source};
use rym::engine::{Engine, Event};
use rym::paste::{Delivery, Skipped};
use rym::shortcut::Shortcuts;
use rym::transcribe::{self, Transcriber};
use rym::{paste, run_loop};

/// Offline push-to-talk dictation.
#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Hold Right Option to record, release to paste the transcript
    Run {
        #[arg(long)]
        model: Option<PathBuf>,
        /// Use this WAV instead of the microphone
        #[arg(long)]
        audio_file: Option<PathBuf>,
    },
    /// Print the transcript of a WAV file
    Transcribe {
        wav: PathBuf,
        #[arg(long)]
        model: Option<PathBuf>,
    },
    /// Paste text into the focused app and restore the clipboard
    Paste { text: String },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Run { model, audio_file } => run(model, audio_file),
        Command::Transcribe { wav, model } => {
            let clip = Clip::from_wav(&wav)?;
            let mut transcriber = load(model)?;
            let started = Instant::now();
            let text = transcriber.transcribe(&clip)?;
            eprintln!(
                "transcribed {:.1} s in {} ms",
                clip.seconds(),
                ms(started, Instant::now())
            );
            println!("{text}");
            Ok(())
        }
        Command::Paste { text } => {
            // Finish within the paste timeout, so that the clipboard is always put back.
            ctrlc::set_handler(|| {})?;
            match paste::aim()(&text)? {
                Delivery::Confirmed => Ok(()),
                other => bail!("{}", explain(other)),
            }
        }
    }
}

fn load(model: Option<PathBuf>) -> Result<Transcriber> {
    let model = model.map_or_else(transcribe::default_model, Ok)?;
    let started = Instant::now();
    let transcriber = Transcriber::load(&model)?;
    eprintln!(
        "loaded {} in {} ms",
        model.display(),
        ms(started, Instant::now())
    );
    Ok(transcriber)
}

fn run(model: Option<PathBuf>, audio_file: Option<PathBuf>) -> Result<()> {
    let source: Box<dyn Source> = match audio_file {
        Some(path) => Box::new(Clip::from_wav(&path)?),
        None => {
            audio::ensure_microphone_access()?;
            Box::new(Microphone::default())
        }
    };
    paste::ensure_access()?;
    let mut transcriber = load(model)?;
    let (engine, events) =
        Engine::new(source, move |clip| transcriber.transcribe(clip), paste::aim);
    let shortcuts = Shortcuts::default();
    engine.watch_hotkey(shortcuts)?;
    let engine = Arc::new(engine);
    let quitting = engine.clone();
    ctrlc::set_handler(move || quitting.shutdown())?;
    eprintln!("ready: hold {} to dictate", shortcuts.hold());
    let reporter = thread::spawn(move || {
        let reported = catch_unwind(AssertUnwindSafe(|| events.iter().for_each(report)));
        if reported.is_err() {
            // The output is closed. Stop dictating, and wait until everything is released.
            engine.shutdown();
            events.iter().for_each(drop);
        }
        run_loop::perform(&CFRunLoop::get_main(), || CFRunLoop::get_current().stop());
        reported.is_ok()
    });
    run_main_loop();
    ensure!(
        reporter.join().is_ok_and(|reported| reported),
        "the output is closed"
    );
    Ok(())
}

/// A run loop returns at once when it has nothing to wait for, so give it a timer that never fires.
fn run_main_loop() {
    extern "C" fn ignore(_: CFRunLoopTimerRef, _: *mut c_void) {}
    let never = CFRunLoopTimer::new(f64::MAX, 0.0, 0, 0, ignore, std::ptr::null_mut());
    CFRunLoop::get_current().add_timer(&never, unsafe { kCFRunLoopDefaultMode });
    CFRunLoop::run_current();
}

fn report(event: Event) {
    match event {
        Event::Recording { opened_in, .. } => {
            eprintln!("recording, open after {} ms", opened_in.as_millis())
        }
        Event::Transcribing { audio, .. } => eprintln!("{:.1} s clip", audio.as_secs_f32()),
        Event::Transcribed { text, latency, .. } => {
            eprintln!("release->transcript {} ms", latency.as_millis());
            println!("{text}");
        }
        Event::Cancelled { .. } => eprintln!("discarded"),
        Event::NoSpeech { .. } => eprintln!("no speech"),
        Event::Delivered {
            delivery: Delivery::Confirmed,
            latency,
            ..
        } => eprintln!("release->pasted {} ms", latency.as_millis()),
        Event::Delivered { delivery, .. } => {
            eprintln!("{}; the text is printed above", explain(delivery))
        }
        Event::Failed { error, .. } => eprintln!("error: {error:#}"),
        Event::Paused => eprintln!("paused"),
        Event::Resumed => eprintln!("resumed"),
    }
}

fn explain(delivery: Delivery) -> &'static str {
    match delivery {
        Delivery::Confirmed => "pasted",
        Delivery::Unconfirmed => "sent the paste, but cannot confirm that it arrived",
        Delivery::Skipped(Skipped::FocusChanged) => "not pasted: the focus changed",
        Delivery::Skipped(Skipped::SecureField) => "not pasted: this is a password field",
    }
}

fn ms(from: Instant, to: Instant) -> u128 {
    to.duration_since(from).as_millis()
}
