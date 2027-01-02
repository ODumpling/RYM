//! Runs the helper process that holds a speech model.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rym::live;

use super::protocol::{Problem, Reply, Request};
use crate::process::{Interrupted, Process};

const LOAD_TIMEOUT: Duration = Duration::from_secs(120);

/// For half a minute of speech at most, which takes less than a second on an M3 Pro.
const READ_TIMEOUT: Duration = Duration::from_secs(60);

/// A process with one loaded model. Dropping it ends the process, which frees the memory.
pub struct Helper {
    program: PathBuf,
    model: PathBuf,
    process: Process<Reply>,
}

/// Its text is for the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Interrupted(Interrupted),
    Problem(Problem),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::Interrupted(Interrupted::Cancelled) | Self::Problem(Problem::Cancelled) => {
                "stopped"
            }
            Self::Interrupted(Interrupted::TimedOut) => "the speech model took too long",
            Self::Interrupted(Interrupted::Stopped) => "the speech model stopped unexpectedly",
            Self::Problem(Problem::Unusable) => "the file is damaged or not supported",
            Self::Problem(Problem::OutOfMemory) => "the speech model ran out of memory",
            Self::Problem(Problem::Endless) => "the speech model did not come to an end",
            Self::Problem(Problem::Failed) => "the speech model failed",
        })
    }
}

impl std::error::Error for Failure {}

impl From<Interrupted> for Failure {
    fn from(interrupted: Interrupted) -> Self {
        Self::Interrupted(interrupted)
    }
}

impl Helper {
    /// Starts `program` and waits until it has loaded `model`.
    pub fn load(program: &Path, model: &Path) -> Result<Self, Failure> {
        Ok(Self {
            process: start(program, model, &|| false)?,
            program: program.into(),
            model: model.into(),
        })
    }

    /// Returns what somebody says in the samples. The model knows no better than its `times`: without
    /// them, all of the text is one segment. Ends soon after `stop` returns true.
    pub fn read(
        &mut self,
        samples: &[f32],
        times: bool,
        stop: &dyn Fn() -> bool,
    ) -> Result<Vec<live::Segment>, Failure> {
        let request = Request::Read {
            samples: samples.len(),
            times,
        };
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut reply = ask(&mut self.process, &request, &bytes, stop);
        if let Err(Failure::Interrupted(Interrupted::Stopped)) = reply {
            // macOS can end the helper to get its memory back, and that must not lose a dictation.
            self.process = start(&self.program, &self.model, stop)?;
            reply = ask(&mut self.process, &request, &bytes, stop);
        }
        let Reply::Text(segments) = reply? else {
            return Err(Failure::Interrupted(self.process.stop()));
        };
        let segments = segments.into_iter().map(|segment| live::Segment {
            start: segment.start,
            end: segment.end,
            text: segment.text,
        });
        Ok(segments.collect())
    }
}

fn start(program: &Path, model: &Path, stop: &dyn Fn() -> bool) -> Result<Process<Reply>, Failure> {
    let mut process = Process::start(program)?;
    match ask(&mut process, &Request::Load(model.into()), &[], stop)? {
        Reply::Loaded => Ok(process),
        _ => Err(Failure::Interrupted(Interrupted::Stopped)),
    }
}

fn ask(
    process: &mut Process<Reply>,
    request: &Request,
    bytes: &[u8],
    stop: &dyn Fn() -> bool,
) -> Result<Reply, Failure> {
    let (cancel, timeout) = match request {
        // It cannot be interrupted.
        Request::Load(_) => (None, LOAD_TIMEOUT),
        _ => (Some(&Request::Cancel), READ_TIMEOUT),
    };
    match process.ask(request, bytes, cancel, timeout, stop)? {
        Reply::Problem(problem) => Err(Failure::Problem(problem)),
        reply => Ok(reply),
    }
}
