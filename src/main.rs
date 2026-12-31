use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::thread;
use std::time::Instant;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use core_foundation::runloop::{
    CFRunLoop, CFRunLoopTimer, CFRunLoopTimerRef, kCFRunLoopDefaultMode,
};
use rym::audio::{self, Clip, Microphone, Source};
use rym::engine::{Engine, Event};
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
        Command::Paste { text } => match paste::paste(&text)? {
            Some(pasted) if pasted.read_at.is_none() => {
                bail!("no app took the text; focus a text field first")
            }
            _ => Ok(()),
        },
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
    let (engine, events) = Engine::new(
        source,
        move |clip| transcriber.transcribe(clip),
        paste::paste_on_main_thread,
    );
    engine.watch_hotkey()?;
    eprintln!("ready: hold Right Option to dictate");
    thread::spawn(move || {
        let reported = catch_unwind(AssertUnwindSafe(|| events.iter().for_each(report)));
        if reported.is_err() {
            // The output is closed. Stop dictating, and wait until everything is released.
            engine.shutdown();
            events.iter().for_each(drop);
        }
        run_loop::perform(&CFRunLoop::get_main(), || CFRunLoop::get_current().stop());
    });
    run_main_loop();
    bail!("dictation stopped")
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
            pasted, latency, ..
        } => {
            match pasted.read_at {
                Some(_) => eprintln!("release->pasted {} ms", latency.as_millis()),
                None => eprintln!("no app took the text; it is printed above"),
            }
            if !pasted.restored {
                eprintln!("the clipboard changed meanwhile; kept the new contents");
            }
        }
        Event::Failed { error, .. } => eprintln!("error: {error:#}"),
    }
}

fn ms(from: Instant, to: Instant) -> u128 {
    to.duration_since(from).as_millis()
}
