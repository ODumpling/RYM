use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use rym::audio::{self, Clip, Recorder};
use rym::session::{Action, Event, Session};
use rym::transcribe::{self, Transcriber};
use rym::{hotkey, paste};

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

struct Job {
    clip: Clip,
    released: Instant,
}

fn run(model: Option<PathBuf>, audio_file: Option<PathBuf>) -> Result<()> {
    let source = Source::open(audio_file.as_deref())?;
    paste::ensure_access()?;
    let mut transcriber = load(model)?;

    let (event_tx, events) = channel();
    let (job_tx, jobs) = channel();
    let tap = thread::spawn(move || hotkey::listen(event_tx));
    thread::spawn(move || capture(&source, events, job_tx));

    for job in jobs {
        if let Err(error) = deliver(&mut transcriber, &job) {
            eprintln!("error: {error:#}");
        }
    }
    tap.join()
        .map_err(|_| anyhow!("hotkey thread panicked"))??;
    bail!("hotkey thread stopped")
}

fn deliver(transcriber: &mut Transcriber, job: &Job) -> Result<()> {
    let text = transcriber.transcribe(&job.clip)?;
    eprintln!(
        "{:.1} s clip, release->transcript {} ms",
        job.clip.seconds(),
        ms(job.released, Instant::now())
    );
    if text.is_empty() {
        eprintln!("no speech");
        return Ok(());
    }
    println!("{text}");
    let Some(pasted) = paste::paste(&text)? else {
        return Ok(());
    };
    match pasted.read_at {
        Some(at) => eprintln!("release->pasted {} ms", ms(job.released, at)),
        None => eprintln!("no app took the text; it is printed above"),
    }
    if !pasted.restored {
        eprintln!("the clipboard changed meanwhile; kept the new contents");
    }
    Ok(())
}

enum Source {
    Microphone,
    File(Clip),
}

enum Take {
    Microphone(Recorder),
    File(Clip),
}

impl Source {
    fn open(audio_file: Option<&Path>) -> Result<Self> {
        match audio_file {
            Some(path) => Clip::from_wav(path).map(Self::File),
            None => audio::ensure_microphone_access().map(|()| Self::Microphone),
        }
    }

    fn start(&self) -> Result<Take> {
        match self {
            Self::Microphone => Recorder::start().map(Take::Microphone),
            Self::File(clip) => Ok(Take::File(clip.clone())),
        }
    }
}

impl Take {
    fn finish(self) -> Result<Clip> {
        match self {
            Self::Microphone(recorder) => recorder.finish().context("microphone"),
            Self::File(clip) => Ok(clip),
        }
    }
}

fn capture(source: &Source, events: Receiver<(Event, Instant)>, jobs: Sender<Job>) {
    let mut session = Session::default();
    let mut take = None;
    for (event, at) in events {
        let Some(action) = session.on(event, at) else {
            continue;
        };
        let previous = take.take();
        match action {
            Action::Start => match source.start() {
                Ok(started) => {
                    eprintln!("recording, open after {} ms", ms(at, Instant::now()));
                    take = Some(started);
                }
                Err(error) => eprintln!("error: {error:#}"),
            },
            Action::Discard => eprintln!("discarded"),
            Action::Finish => match previous.map(Take::finish) {
                Some(Ok(clip)) => {
                    if jobs.send(Job { clip, released: at }).is_err() {
                        return;
                    }
                }
                Some(Err(error)) => eprintln!("error: {error:#}"),
                None => {}
            },
        }
    }
}

fn ms(from: Instant, to: Instant) -> u128 {
    to.duration_since(from).as_millis()
}
