//! Runs a language model for RYM in a process of its own, without a network.
//!
//! RYM links whisper.cpp, this links llama.cpp, and `rym-speech-model` links transcribe.cpp. Each brings
//! its own version of ggml, and one program can hold only one of them. The linker picks one, often
//! without a warning, so never use llama.cpp in the app or `rym` in here. RYM frees all the memory of the model by ending this
//! process, and a failure in here does not reach dictation.

mod model;
#[path = "../../language_model/protocol.rs"]
mod protocol;
#[path = "../../sandbox.rs"]
mod sandbox;
mod template;

use std::ffi::c_int;
use std::io::{BufRead, Write, stdin, stdout};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::thread;

use anyhow::Result;

use crate::model::Model;
use crate::protocol::{Problem, Reply, Request};

unsafe extern "C" {
    fn _exit(status: c_int) -> !;
}

/// Counts the requests that `Cancel` ends.
static CANCELLED: AtomicU64 = AtomicU64::new(0);

fn main() -> Result<()> {
    sandbox::enter()?;
    let (sender, requests) = channel();
    thread::spawn(move || {
        let mut count = 0;
        for line in stdin().lock().lines() {
            let Some(request) = line.ok().and_then(|line| serde_json::from_str(&line).ok()) else {
                break;
            };
            match request {
                Request::Cancel => CANCELLED.store(count, Ordering::Relaxed),
                request => {
                    count += 1;
                    let _ = sender.send((count, request));
                }
            }
        }
        // RYM is gone. Not `exit`, because ggml aborts in it while a model is loaded.
        unsafe { _exit(0) };
    });

    let mut model = None;
    for (number, request) in requests {
        let cancelled = || CANCELLED.load(Ordering::Relaxed) >= number;
        let reply = match (request, &mut model) {
            (Request::Check(path), None) => model::check(&path).map(|()| Reply::Checked),
            (Request::Load(path), None) => Model::load(&path).map(|loaded| {
                model = Some(loaded);
                Reply::Loaded
            }),
            (
                Request::Generate {
                    messages,
                    max_tokens,
                },
                Some(model),
            ) => model
                .generate(&messages, max_tokens, cancelled)
                .map(Reply::Text),
            (Request::Measure(messages), Some(model)) => model.room(&messages).map(Reply::Room),
            _ => Err(Problem::Failed),
        };
        let mut line = serde_json::to_string(&reply.unwrap_or_else(Reply::Problem))?;
        line.push('\n');
        stdout().write_all(line.as_bytes())?;
    }
    Ok(())
}
