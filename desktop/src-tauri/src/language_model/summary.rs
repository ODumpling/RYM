//! Has the chosen model write the summary of a meeting, one step after another. Between two steps, and
//! in the middle of one, a take can have the model. The summary then does the step again.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rym::summary::{Failure, Prompt, Writer};
use tauri::AppHandle;

use super::helper;
use super::protocol::{Message, Problem};
use super::{Attempt, Need, with_helper};

/// For one step, on a Mac many times slower than an M3 Pro. The user can cancel earlier.
const TIMEOUT: Duration = Duration::from_secs(600);

/// For [`rym::summary::Job::run`], in a worker. It uses only the model on this Mac.
#[expect(dead_code, reason = "the review screen of a meeting will use it")]
pub fn writer(app: &AppHandle, cancelled: Arc<AtomicBool>) -> impl Writer {
    Local {
        app: app.clone(),
        cancelled,
    }
}

struct Local {
    app: AppHandle,
    cancelled: Arc<AtomicBool>,
}

impl Local {
    fn ask<T>(&self, work: impl Fn(Attempt) -> Result<T, helper::Failure>) -> Result<T, Failure> {
        let cancelled = || self.cancelled.load(Ordering::Relaxed);
        loop {
            let mut problem = None;
            let result = with_helper(&self.app, Need::Summary(&cancelled), |attempt| {
                work(attempt).inspect_err(|failure| {
                    if let helper::Failure::Problem(found) = failure {
                        problem = Some(found.clone());
                    }
                })
            });
            match (result, problem) {
                (Ok(answer), _) => return Ok(answer),
                (Err(_), _) if cancelled() => return Err(Failure::Cancelled),
                // It gave way to a take. If RYM quits instead, the next round fails.
                (Err(_), Some(Problem::Cancelled)) => {}
                (Err(_), Some(Problem::Endless)) => return Err(Failure::Endless),
                (Err(error), _) => return Err(Failure::Other(error)),
            }
        }
    }
}

impl Writer for Local {
    fn room(&mut self, prompt: &Prompt) -> Result<usize, Failure> {
        let room =
            self.ask(|Attempt { helper, give_up }| helper.room(messages(prompt), TIMEOUT, give_up));
        room.map(|room| room as usize)
    }

    fn write(&mut self, prompt: &Prompt, max_tokens: usize) -> Result<String, Failure> {
        self.ask(|Attempt { helper, give_up }| {
            helper.generate(messages(prompt), max_tokens as u32, TIMEOUT, give_up)
        })
    }
}

fn messages(prompt: &Prompt) -> Vec<Message> {
    let example = prompt.example.iter();
    let example = example.map(|(asked, answer)| (asked.clone(), answer.to_string()));
    helper::messages(prompt.task, example.collect(), prompt.request.clone())
}
