use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Result, bail, ensure};
use clap::{Parser, Subcommand};
use rym::audio::{self, Clip, Microphone, Source};
use rym::claim::Claim;
use rym::engine::{Engine, Event};
use rym::paste::Delivery;
use rym::quiet::quiet;
use rym::shortcut::Shortcuts;
use rym::transcribe::{self, Transcriber};
#[cfg(target_os = "macos")]
use rym::typing::{self, Layout, Route};
use rym::{paste, run_loop};

/// Offline push-to-talk dictation.
#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Hold Right Option on a Mac, or Right Control elsewhere, to record. Release to paste the transcript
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
    /// Type text into the focused app key by key, for a remote desktop that takes no paste
    #[cfg(target_os = "macos")]
    Type {
        text: String,
        /// The keyboard layout of the remote computer
        #[arg(long, value_enum, default_value = "gb")]
        layout: Layout,
        #[arg(long, value_enum, default_value = "app")]
        route: Route,
        /// Seconds to go to the other app
        #[arg(long, default_value_t = 5)]
        delay: u64,
        /// Milliseconds for each character
        #[arg(long, default_value_t = 12)]
        pause: u64,
    },
}

fn main() -> Result<()> {
    #[cfg(target_os = "linux")]
    paste::hold_clipboard();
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
                other => bail!("{other}"),
            }
        }
        #[cfg(target_os = "macos")]
        Command::Type {
            text,
            layout,
            route,
            delay,
            pause,
        } => {
            use std::time::Duration;
            paste::ensure_access()?;
            eprintln!("typing in {delay} s: click into the field now");
            std::thread::sleep(Duration::from_secs(delay));
            typing::type_text(&text, layout, route, Duration::from_millis(pause))?;
            eprintln!("typed");
            Ok(())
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
    // Until the end, when the engine has released the hotkey.
    let Some(_claim) = Claim::take()? else {
        bail!("only one RYM can dictate at a time; quit the app or the other `rym run` first");
    };
    let source: Box<dyn Source> = match audio_file {
        Some(path) => Box::new(Clip::from_wav(&path)?),
        None => {
            audio::ensure_microphone_access()?;
            Box::new(quiet(Microphone::default()))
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
    let reported = run_loop::serve(move || {
        let reported = catch_unwind(AssertUnwindSafe(|| events.iter().for_each(report)));
        if reported.is_err() {
            // The output is closed. Stop dictating, and wait until everything is released.
            engine.shutdown();
            events.iter().for_each(drop);
        }
        reported.is_ok()
    });
    ensure!(reported, "the output is closed");
    Ok(())
}

fn report(event: Event) {
    eprintln!("{event}");
    match event {
        Event::Transcribed { text, .. } => println!("{text}"),
        Event::Delivered { delivery, .. } if delivery != Delivery::Confirmed => {
            eprintln!("the text is printed above");
        }
        _ => {}
    }
}

fn ms(from: Instant, to: Instant) -> u128 {
    to.duration_since(from).as_millis()
}
