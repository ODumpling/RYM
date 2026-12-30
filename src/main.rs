use std::path::PathBuf;
use std::time::Instant;

use anyhow::Result;
use clap::{Parser, Subcommand};
use rym::audio::Clip;
use rym::transcribe::{self, Transcriber};

/// Offline push-to-talk dictation.
#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print the transcript of a WAV file
    Transcribe {
        wav: PathBuf,
        #[arg(long)]
        model: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    match Cli::parse().command {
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

fn ms(from: Instant, to: Instant) -> u128 {
    to.duration_since(from).as_millis()
}
