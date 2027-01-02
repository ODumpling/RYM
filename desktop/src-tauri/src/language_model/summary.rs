//! Has the chosen model write the summary of a meeting, one step after another. A dictation comes first,
//! from its first moment on, also in the middle of a step. The summary then does the step again.

use std::time::Duration;

use rym::summary::{Failure, Prompt, Writer};
use tauri::{AppHandle, Manager};

use super::helper;
use super::protocol::{Message, Problem};
use super::{Attempt, Explained, Need, Slot, with_helper};
use crate::dictation::Dictation;

/// For one step, on a Mac many times slower than an M3 Pro. The user can cancel earlier.
const TIMEOUT: Duration = Duration::from_secs(600);

/// For [`rym::summary::Job::run`], in a worker. It uses only the model on this Mac, until `cancelled`.
pub fn writer<'a>(app: &'a AppHandle, cancelled: &'a dyn Fn() -> bool) -> impl Writer + 'a {
    Local { app, cancelled }
}

struct Local<'a> {
    app: &'a AppHandle,
    cancelled: &'a dyn Fn() -> bool,
}

impl Local<'_> {
    fn ask<T>(&self, work: impl Fn(Attempt) -> Result<T, helper::Failure>) -> Result<T, Failure> {
        let cancelled = self.cancelled;
        // Also one that needs only the speech model, because both models share the GPU.
        let dictates = &|| self.app.state::<Dictation>().has_takes();
        let need = Need::Summary {
            cancelled,
            dictates,
        };
        loop {
            let error = match with_helper(self.app, Slot::Formatting, need, &work) {
                Ok(answer) => return Ok(answer),
                Err(_) if cancelled() => return Err(Failure::Cancelled),
                Err(error) => error,
            };
            let explained = error.downcast_ref::<Explained>();
            let explained = explained.filter(|explained| !explained.unwanted);
            match explained.map(|explained| &explained.failure) {
                // It gave way to a take, perhaps while the model was loading. If RYM quits instead, the
                // next round fails.
                Some(helper::Failure::Problem(Problem::Cancelled)) => {}
                Some(helper::Failure::Problem(Problem::Endless)) => return Err(Failure::Endless),
                _ => return Err(Failure::Other(error)),
            }
        }
    }
}

impl Writer for Local<'_> {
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
