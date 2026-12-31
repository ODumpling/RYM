use std::time::{Duration, Instant};

pub const MIN_HOLD: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    /// The push-to-talk key went down.
    Press,
    /// The push-to-talk key came up.
    Release,
    /// Any other key went down.
    OtherKey,
    Start,
    Stop,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Record a new take, discarding any current one.
    Start,
    Finish,
    Discard,
}

#[derive(Debug, Default)]
pub enum Session {
    #[default]
    Idle,
    /// Recording while the push-to-talk key is down.
    Held { since: Instant },
    /// Recording until told to stop. Keys do not affect it.
    HandsFree,
}

impl Session {
    pub fn on(&mut self, input: Input, at: Instant) -> Option<Action> {
        let (next, action) = match (&*self, input) {
            (Session::Idle | Session::Held { .. }, Input::Press) => {
                (Session::Held { since: at }, Action::Start)
            }
            (Session::Idle, Input::Start) => (Session::HandsFree, Action::Start),
            (Session::Idle, _) | (_, Input::Start) => return None,
            (_, Input::Stop) => (Session::Idle, Action::Finish),
            (_, Input::Cancel) => (Session::Idle, Action::Discard),
            (Session::HandsFree, _) => return None,
            (Session::Held { since }, Input::Release) if at.duration_since(*since) >= MIN_HOLD => {
                (Session::Idle, Action::Finish)
            }
            (Session::Held { .. }, Input::Release | Input::OtherKey) => {
                (Session::Idle, Action::Discard)
            }
        };
        *self = next;
        Some(action)
    }
}
