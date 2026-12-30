use std::time::{Duration, Instant};

use rym::session::{Action::*, Event::*, MIN_HOLD, Session};

#[test]
fn events_map_to_actions() {
    let start = Instant::now();
    let long = MIN_HOLD.as_millis() as u64;
    for (name, events, expected) in [
        (
            "hold then release",
            vec![(Press, 0), (Release, long)],
            vec![Some(Start), Some(Finish)],
        ),
        (
            "short tap",
            vec![(Press, 0), (Release, long - 1)],
            vec![Some(Start), Some(Discard)],
        ),
        (
            "another key cancels and the release is ignored",
            vec![(Press, 0), (OtherKey, 900), (OtherKey, 950), (Release, 999)],
            vec![Some(Start), Some(Discard), None, None],
        ),
        (
            "typing while idle",
            vec![(OtherKey, 0), (Release, 10)],
            vec![None, None],
        ),
        (
            "a lost release starts over, timed from the new press",
            vec![(Press, 0), (Press, 5_000), (Release, 5_000 + long - 1)],
            vec![Some(Start), Some(Start), Some(Discard)],
        ),
        (
            "back to back",
            vec![(Press, 0), (Release, 500), (Press, 501), (Release, 1_001)],
            vec![Some(Start), Some(Finish), Some(Start), Some(Finish)],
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
