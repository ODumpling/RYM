//! Runs a speech model that whisper.cpp cannot load for RYM, in a process of its own without a network.
//!
//! This links transcribe.cpp, which brings its own version of ggml, like llama.cpp in
//! `rym-language-model`. So never use transcribe.cpp in the app or in there, or `rym` in here. A failure
//! in here, such as with a damaged file, does not end the app.

mod model;
#[path = "../../speech/protocol.rs"]
mod protocol;
#[path = "../../sandbox.rs"]
mod sandbox;

use std::ffi::c_int;
use std::io::{BufRead, Read, Write, stdin, stdout};
use std::sync::mpsc::{Sender, channel};
use std::thread;

use anyhow::Result;
use transcribe_cpp::CancelToken;

use crate::model::Model;
use crate::protocol::{Problem, Reply, Request};

unsafe extern "C" {
    fn _exit(status: c_int) -> !;
}

fn main() -> Result<()> {
    sandbox::enter()?;
    let cancel = CancelToken::new();
    let (sender, requests) = channel();
    let canceller = cancel.clone();
    thread::spawn(move || {
        let _ = listen(&sender, &canceller);
        // RYM is gone. Not `exit`, because ggml can abort in it while a model is loaded.
        unsafe { _exit(0) };
    });

    let mut model = None;
    for (request, samples) in requests {
        let reply = match (request, &mut model) {
            (Request::Load(path), None) => Model::load(&path, &cancel).map(|loaded| {
                model = Some(loaded);
                Reply::Loaded
            }),
            (Request::Read { times, .. }, Some(model)) => {
                model.read(&samples, times).map(Reply::Text)
            }
            _ => Err(Problem::Failed),
        };
        let mut line = serde_json::to_string(&reply.unwrap_or_else(Reply::Problem))?;
        line.push('\n');
        stdout().write_all(line.as_bytes())?;
    }
    Ok(())
}

/// Passes each request on with its samples, until RYM sends no more.
fn listen(requests: &Sender<(Request, Vec<f32>)>, cancel: &CancelToken) -> Result<()> {
    let mut input = stdin().lock();
    let mut line = String::new();
    while input.read_line(&mut line)? > 0 {
        let request = serde_json::from_str(&line)?;
        line.clear();
        let mut bytes = Vec::new();
        match request {
            // RYM waits for the reply before its next request, so this is for the last one.
            Request::Cancel => {
                cancel.cancel();
                continue;
            }
            Request::Read { samples, .. } => {
                bytes.resize(samples * size_of::<f32>(), 0);
                input.read_exact(&mut bytes)?;
            }
            Request::Load(_) => {}
        }
        let (samples, _) = bytes.as_chunks();
        let samples = samples.iter().map(|bytes| f32::from_le_bytes(*bytes));
        cancel.reset();
        requests.send((request, samples.collect()))?;
    }
    Ok(())
}
