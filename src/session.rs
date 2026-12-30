use std::time::{Duration, Instant};

pub const MIN_HOLD: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Press,
    Release,
    OtherKey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Start,
    Finish,
    Discard,
}

#[derive(Debug, Default)]
pub enum Session {
    #[default]
    Idle,
    Recording {
        since: Instant,
    },
}

impl Session {
    pub fn on(&mut self, event: Event, at: Instant) -> Option<Action> {
        let (next, action) = match (&*self, event) {
            (_, Event::Press) => (Session::Recording { since: at }, Action::Start),
            (Session::Idle, _) => return None,
            (Session::Recording { since }, Event::Release)
                if at.duration_since(*since) >= MIN_HOLD =>
            {
                (Session::Idle, Action::Finish)
            }
            (Session::Recording { .. }, _) => (Session::Idle, Action::Discard),
        };
        *self = next;
        Some(action)
    }
}
