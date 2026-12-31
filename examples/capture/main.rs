//! Measures and checks the real microphone. `scripts/capture.sh` runs everything.

mod core_audio;
mod startup;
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
}

fn main() -> Result<()> {
    let check = Check::parse();
    rym::audio::ensure_microphone_access()?;
    match check {
        Check::Startup { rounds, idle } => startup::run(rounds, idle),
    }
}
