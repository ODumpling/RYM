use std::time::{Duration, Instant};

use rym::session::Action::{self, Discard, Finish};
use rym::session::Input::{self, Cancel, OtherKey, Pause, Press, Release, Resume, Stop, Toggle};
use rym::session::{MIN_HOLD, Session};

#[test]
fn events_map_to_actions() {
    let start = Instant::now();
    let long = MIN_HOLD.as_millis() as u64;
    for (name, events, expected) in [
        (
            "hold then release",
            vec![(Press, 0), (Release, long)],
            vec![Some(Action::Start), Some(Finish)],
        ),
        (
            "short tap",
            vec![(Press, 0), (Release, long - 1)],
            vec![Some(Action::Start), Some(Discard)],
        ),
        (
            "another key cancels and the release is ignored",
            vec![(Press, 0), (OtherKey, 900), (OtherKey, 950), (Release, 999)],
            vec![Some(Action::Start), Some(Discard), None, None],
        ),
        (
            "typing while idle",
            vec![(OtherKey, 0), (Release, 10)],
            vec![None, None],
        ),
        (
            "a lost release starts over, timed from the new press",
            vec![(Press, 0), (Press, 5_000), (Release, 5_000 + long - 1)],
            vec![Some(Action::Start), Some(Action::Start), Some(Discard)],
        ),
        (
            "back to back",
            vec![(Press, 0), (Release, 500), (Press, 501), (Release, 1_001)],
            vec![
                Some(Action::Start),
                Some(Finish),
                Some(Action::Start),
                Some(Finish),
            ],
        ),
        (
            "a hands-free take ignores keys and has no minimum length",
            vec![
                (Input::Start, 0),
                (Press, 1),
                (Release, 2),
                (OtherKey, 3),
                (Stop, 4),
            ],
            vec![Some(Action::Start), None, None, None, Some(Finish)],
        ),
        (
            "a second start does not restart the take",
            vec![(Input::Start, 0), (Input::Start, 1), (Cancel, 2)],
            vec![Some(Action::Start), None, Some(Discard)],
        ),
        (
            "stop and cancel also end a held take",
            vec![(Press, 0), (Stop, 1), (Release, 2), (Press, 3), (Cancel, 4)],
            vec![
                Some(Action::Start),
                Some(Finish),
                None,
                Some(Action::Start),
                Some(Discard),
            ],
        ),
        (
            "the hands-free key starts a take and finishes it the next time, for take after take",
            vec![
                (Toggle, 0),
                (Toggle, 60_000),
                (Toggle, 60_001),
                (Toggle, 60_002),
                (Press, 60_003),
                (Release, 60_003 + long),
                (Toggle, 61_000),
            ],
            vec![
                Some(Action::Start),
                Some(Finish),
                Some(Action::Start),
                Some(Finish),
                Some(Action::Start),
                Some(Finish),
                Some(Action::Start),
            ],
        ),
        (
            "push-to-talk and other keys do not end a hands-free take",
            vec![
                (Toggle, 0),
                (Press, 500),
                (OtherKey, 600),
                (Release, 1_000),
                (Toggle, 1_100),
            ],
            vec![Some(Action::Start), None, None, None, Some(Finish)],
        ),
        (
            "cancel ends a hands-free take, and the next use starts a new one",
            vec![(Toggle, 0), (Cancel, 500), (Cancel, 501), (Toggle, 600)],
            vec![
                Some(Action::Start),
                Some(Discard),
                None,
                Some(Action::Start),
            ],
        ),
        (
            "the hands-free key during a hold cancels the hold like any other key",
            vec![(Press, 0), (Toggle, 500), (Release, 600), (Toggle, 700)],
            vec![
                Some(Action::Start),
                Some(Discard),
                None,
                Some(Action::Start),
            ],
        ),
        (
            "pause ends a hands-free take, and the key does nothing until resume",
            vec![
                (Toggle, 0),
                (Pause, 100),
                (Toggle, 200),
                (Resume, 300),
                (Toggle, 400),
            ],
            vec![
                Some(Action::Start),
                Some(Action::Pause),
                None,
                Some(Action::Resume),
                Some(Action::Start),
            ],
        ),
        (
            "stop and cancel while idle",
            vec![(Stop, 0), (Cancel, 1)],
            vec![None, None],
        ),
        (
            "pause ends a held take, and a hold that began before resume does nothing",
            vec![
                (Press, 0),
                (Pause, 400),
                (Release, 500),
                (Press, 600),
                (Input::Start, 700),
                (Pause, 800),
                (Resume, 900),
                (Release, 1_000),
                (Resume, 1_100),
                (Press, 1_200),
            ],
            vec![
                Some(Action::Start),
                Some(Action::Pause),
                None,
                None,
                None,
                None,
                Some(Action::Resume),
                None,
                None,
                Some(Action::Start),
            ],
        ),
    ] {
        let mut session = Session::default();
        let actions: Vec<_> = events
            .into_iter()
            .map(|(event, ms)| session.on(event, start + Duration::from_millis(ms)))
            .collect();
        assert_eq!(actions, expected, "{name}");
    }
}
