//! What the reader of the events has not taken yet.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

use super::{Buffer, Event, Track};
use crate::audio::Clip;

/// The sound that may wait, of both tracks together. A reader that falls behind further loses what
/// comes next, so that a stuck disk does not fill the memory.
const LIMIT: usize = 60 * Clip::RATE as usize;

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    events: VecDeque<Event>,
    samples: usize,
    ended: bool,
}

/// Dropping it ends the events.
pub struct Queue(Arc<Shared>);

/// The events of a meeting. They end once every input is released.
pub struct Events(Arc<Shared>);

pub fn new() -> (Queue, Events) {
    let shared = Arc::<Shared>::default();
    (Queue(shared.clone()), Events(shared))
}

impl Queue {
    pub fn push(&self, event: Event) {
        let mut state = self.0.state.lock().unwrap();
        match event {
            Event::Audio(buffer) if state.samples + buffer.samples.len() > LIMIT => {
                state.drop_sound(&buffer);
            }
            event => {
                if let Event::Audio(buffer) = &event {
                    state.samples += buffer.samples.len();
                }
                state.events.push_back(event);
            }
        }
        self.0.changed.notify_one();
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().ended = true;
        self.0.changed.notify_one();
    }
}

impl State {
    /// One event for a longer loss, so that this does not grow either.
    fn drop_sound(&mut self, buffer: &Buffer) {
        let mut newest = self.events.iter_mut().rev();
        match newest.find(|event| track(event) == buffer.track) {
            Some(Event::Dropped { to, .. }) => *to = buffer.end(),
            _ => self.events.push_back(Event::Dropped {
                track: buffer.track,
                from: buffer.at,
                to: buffer.end(),
            }),
        }
    }
}

fn track(event: &Event) -> Track {
    match event {
        Event::Audio(buffer) => buffer.track,
        Event::On { track, .. }
        | Event::Dropped { track, .. }
        | Event::Silent { track, .. }
        | Event::Heard { track, .. }
        | Event::Off { track, .. } => *track,
    }
}

impl Iterator for Events {
    type Item = Event;

    /// Waits for the next event.
    fn next(&mut self) -> Option<Event> {
        let mut state = self.0.state.lock().unwrap();
        loop {
            if let Some(event) = state.events.pop_front() {
                if let Event::Audio(buffer) = &event {
                    state.samples -= buffer.samples.len();
                }
                return Some(event);
            }
            if state.ended {
                return None;
            }
            state = self.0.changed.wait(state).unwrap();
        }
    }
}
