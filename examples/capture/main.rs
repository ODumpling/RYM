//! Measures and checks the real microphone. `scripts/capture.sh` runs everything. Only for a Mac.
#![cfg_attr(not(target_os = "macos"), allow(unused))]

#[cfg(target_os = "macos")]
mod change;
#[cfg(target_os = "macos")]
mod core_audio;
#[cfg(target_os = "macos")]
mod first_word;
#[cfg(target_os = "macos")]
mod speaker;
#[cfg(target_os = "macos")]
mod startup;
#[cfg(target_os = "macos")]
mod timed;

use anyhow::Result;
use clap::Parser;

#[derive(Parser)]
enum Check {
    /// Time from a press to the first recorded sample, for a stream built on the press and for a
    /// stream built before it
    Startup {
        #[arg(long, default_value_t = 15)]
        rounds: usize,
        /// Seconds without recording before each press
        #[arg(long, default_value_t = 0.5)]
        idle: f32,
    },
    /// Plays sentences through the speakers that begin at the press, and compares the transcripts
    FirstWord {
        /// A voice that `say` knows
        #[arg(long, default_value = "Samantha")]
        voice: String,
    },
    /// Changes and removes the default input before and during takes, and checks each clip.
    /// Restores the default input and its sample rate
    Change,
}

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() -> Result<()> {
    let check = Check::parse();
    rym::audio::ensure_microphone_access()?;
    match check {
        Check::Startup { rounds, idle } => startup::run(rounds, idle),
        Check::FirstWord { voice } => first_word::run(&voice),
        Check::Change => change::run(),
    }
}
