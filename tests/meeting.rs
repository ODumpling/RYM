//! A meeting on inputs that the tests control.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use anyhow::{Result, bail};
use rym::audio::Clip;
use rym::meeting::{Event, Events, HostTime, Inputs, JITTER, Meeting, Opened, Sink, Track, Why};

const BOTH: [Track; 2] = [Track::Microphone, Track::System];

/// Fake hardware that plays a constant level, a different one for each device.
#[derive(Clone, Default)]
struct Hardware(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    /// The device that each track would open, and its level.
    devices: HashMap<Track, (u64, f32)>,
    open: Vec<Source>,
    next: u64,
    opened: usize,
    stalled: bool,
    /// The input that takes long to close, and whether it closes now.
    slow_to_close: Option<(Track, Duration)>,
    closing: bool,
    /// The microphones have a third of the usual sample rate.
    slow: bool,
    /// An app plays, or keeps its output open.
    playing: bool,
    /// The number of the first input that hears the system audio. The ones before it are stuck.
    working: usize,
    /// How often the system audio still fails to open.
    refusals: usize,
    /// The stuck ones hear a part of each buffer, not nothing.
    cuts: bool,
}

struct Source {
    number: usize,
    track: Track,
    level: f32,
    sink: Sink,
}

impl State {
    fn rate(&self, track: Track) -> u32 {
        if self.slow && track == Track::Microphone {
            16_000
        } else {
            48_000
        }
    }
}

impl Hardware {
    fn new() -> Self {
        let hardware = Self::default();
        hardware.connect(Track::Microphone, 0.25);
        hardware.connect(Track::System, 0.5);
        // Every 10 ms, like a sound card.
        let state = Arc::downgrade(&hardware.0);
        thread::spawn(move || {
            let mut from = HostTime::now();
            while let Some(state) = state.upgrade() {
                let to = HostTime::now();
                let count = (to - from).as_nanos() as usize * 48 / 1_000_000;
                let state = state.lock().unwrap();
                for source in &state.open {
                    if !state.stalled {
                        let count = count * state.rate(source.track) as usize / 48_000;
                        let is_stuck =
                            source.track == Track::System && source.number < state.working;
                        let level = if is_stuck { 0.0 } else { source.level };
                        let mut samples = vec![level; count];
                        if is_stuck && state.cuts {
                            samples[..count / 2].fill(source.level);
                        }
                        source.sink.hear(from, samples);
                    }
                }
                drop(state);
                from = from + Duration::from_nanos(count as u64 * 1_000_000 / 48);
                thread::sleep(Duration::from_millis(10));
            }
        });
        hardware
    }

    fn connect(&self, track: Track, level: f32) {
        let mut state = self.0.lock().unwrap();
        state.next += 1;
        let device = (state.next, level);
        state.devices.insert(track, device);
    }

    fn disconnect(&self, track: Track) {
        self.0.lock().unwrap().devices.remove(&track);
    }

    fn stall(&self, stalled: bool) {
        self.0.lock().unwrap().stalled = stalled;
    }

    fn close_slowly(&self, track: Track, ms: u64) {
        self.0.lock().unwrap().slow_to_close = Some((track, Duration::from_millis(ms)));
    }

    /// Waits until the slow input starts to close.
    fn wait_for_close(&self) {
        while !self.0.lock().unwrap().closing {
            wait(1);
        }
    }

    fn open(&self) -> Vec<Track> {
        let mut open: Vec<_> = self
            .0
            .lock()
            .unwrap()
            .open
            .iter()
            .map(|it| it.track)
            .collect();
        open.sort();
        open
    }

    fn opened(&self) -> usize {
        self.0.lock().unwrap().opened
    }

    fn meeting(&self, tracks: &[Track]) -> (Meeting, Events) {
        Meeting::start(Box::new(self.clone()), tracks)
    }
}

struct Guard(Hardware, Track, usize);

impl Drop for Guard {
    fn drop(&mut self) {
        let slow = self.0.0.lock().unwrap().slow_to_close;
        if let Some((_, time)) = slow.filter(|slow| slow.0 == self.1) {
            self.0.0.lock().unwrap().closing = true;
            thread::sleep(time);
        }
        self.0
            .0
            .lock()
            .unwrap()
            .open
            .retain(|it| it.number != self.2);
    }
}

impl Inputs for Hardware {
    fn current(&mut self, track: Track) -> Option<u64> {
        let state = self.0.lock().unwrap();
        Some(state.devices.get(&track)?.0 << 32 | u64::from(state.rate(track)))
    }

    fn open(&mut self, track: Track, sink: Sink) -> Result<Opened> {
        let mut state = self.0.lock().unwrap();
        state.opened += 1;
        if track == Track::System && state.refusals > 0 {
            state.refusals -= 1;
            bail!("the system audio is busy");
        }
        let Some((id, level)) = state.devices.get(&track).copied() else {
            bail!("nothing is connected");
        };
        let number = state.opened;
        state.open.push(Source {
            number,
            track,
            level,
            sink,
        });
        Ok(Opened {
            name: format!("device {id}"),
            rate: state.rate(track),
            guard: Box::new(Guard(self.clone(), track, number)),
        })
    }

    fn is_playing(&mut self) -> bool {
        self.0.lock().unwrap().playing
    }
}

fn wait(ms: u64) {
    thread::sleep(Duration::from_millis(ms));
}

fn of(events: &[Event], track: Track) -> Vec<Event> {
    let is_it = |event: &&Event| match event {
        Event::Audio(buffer) => buffer.track == track,
        Event::On { track: other, .. }
        | Event::Dropped { track: other, .. }
        | Event::Silent { track: other, .. }
        | Event::Heard { track: other, .. }
        | Event::Off { track: other, .. } => *other == track,
    };
    events.iter().filter(is_it).cloned().collect()
}

/// Checks that the events cover all time from each `On` to its `Off`, and returns these times.
fn covered(events: &[Event], track: Track) -> Vec<(HostTime, HostTime)> {
    let near = |a: HostTime, b: HostTime| a.0.abs_diff(b.0) <= JITTER.as_nanos() as u64;
    let mut spans = Vec::new();
    let mut on: Option<(HostTime, HostTime)> = None;
    for event in of(events, track) {
        match event {
            Event::On { at, .. } => {
                assert!(on.is_none(), "on twice");
                on = Some((at, at));
            }
            Event::Audio(buffer) => {
                let (_, end) = on.as_mut().expect("sound while off");
                assert!(near(buffer.at, *end), "a hole before {buffer:?}");
                *end = buffer.end();
            }
            Event::Dropped { from, to, .. } => {
                let (_, end) = on.as_mut().expect("a loss while off");
                assert!(near(from, *end));
                *end = to;
            }
            Event::Off { at, .. } => {
                if let Some((start, end)) = on.take() {
                    assert!(near(at, end), "it ended {:?} early", at - end);
                    spans.push((start, at));
                }
            }
            Event::Silent { .. } | Event::Heard { .. } => {}
        }
    }
    assert!(on.is_none(), "still on");
    spans
}

fn whys(events: &[Event], track: Track) -> Vec<Why> {
    let why = |event| match event {
        Event::Off { why, .. } => Some(why),
        _ => None,
    };
    of(events, track).into_iter().filter_map(why).collect()
}

#[test]
fn both_tracks_stay_apart_on_one_clock() {
    let hardware = Hardware::new();
    let before = HostTime::now();
    let (meeting, events) = hardware.meeting(&BOTH);
    wait(700);
    assert_eq!(hardware.open(), BOTH);
    meeting.stop();
    let events: Vec<_> = events.collect();
    assert_eq!(hardware.open(), []);
    for (track, level) in [(Track::Microphone, 0.25), (Track::System, 0.5)] {
        let spans = covered(&events, track);
        let [(start, end)] = spans[..] else {
            panic!("{spans:?}");
        };
        assert!(start >= before && end <= HostTime::now());
        assert!(end - start > Duration::from_millis(600));
        assert_eq!(whys(&events, track), [Why::Stopped]);
        for event in of(&events, track) {
            let Event::Audio(buffer) = event else {
                continue;
            };
            assert!(buffer.samples.len() <= Clip::RATE as usize / 5);
            assert!(
                buffer.peak() < level + 0.1,
                "{} in {track:?}",
                buffer.peak()
            );
        }
    }
}

#[test]
fn paused_time_has_no_sound_and_no_open_input() {
    let hardware = Hardware::new();
    hardware.close_slowly(Track::Microphone, 150);
    let (meeting, events) = hardware.meeting(&BOTH);
    wait(300);
    let paused = HostTime::now();
    meeting.pause();
    wait(300);
    assert_eq!(hardware.open(), []);
    let resumed = HostTime::now();
    meeting.resume();
    wait(300);
    drop(meeting);
    let events: Vec<_> = events.collect();
    for track in BOTH {
        let spans = covered(&events, track);
        assert_eq!(spans.len(), 2);
        assert!(spans[0].1 <= paused + JITTER && spans[1].0 >= resumed);
        assert_eq!(whys(&events, track), [Why::Paused, Why::Stopped]);
    }
}

#[test]
fn a_pause_while_the_microphone_still_closes_is_exact() {
    let hardware = Hardware::new();
    hardware.close_slowly(Track::Microphone, 150);
    let (meeting, events) = hardware.meeting(&BOTH);
    wait(300);
    meeting.mute();
    wait(50);
    let paused = HostTime::now();
    meeting.pause();
    wait(400);
    meeting.stop();
    let events: Vec<_> = events.collect();
    let [(_, end)] = covered(&events, Track::System)[..] else {
        panic!("{events:?}");
    };
    assert!(end <= paused + JITTER, "{:?} late", end - paused);
    assert!(paused - end <= JITTER + Duration::from_millis(15));
}

/// Both inputs are lost, and the system audio is back while the microphone still closes.
fn lose_both(hardware: &Hardware) {
    hardware.close_slowly(Track::Microphone, 150);
    wait(300);
    hardware.stall(true);
    hardware.wait_for_close();
    hardware.stall(false);
    wait(50);
}

#[test]
fn a_pause_while_a_lost_input_closes_is_exact() {
    let hardware = Hardware::new();
    let (meeting, events) = hardware.meeting(&BOTH);
    lose_both(&hardware);
    let paused = HostTime::now();
    meeting.pause();
    wait(400);
    meeting.stop();
    let events: Vec<_> = events.collect();
    let (_, end) = *covered(&events, Track::System).last().unwrap();
    assert!(end <= paused + JITTER, "{:?} late", end - paused);
    assert!(
        paused - end < Duration::from_millis(30),
        "{:?} early",
        paused - end
    );
}

#[test]
fn a_mute_while_a_lost_input_closes_cuts_no_system_audio() {
    let hardware = Hardware::new();
    let (meeting, events) = hardware.meeting(&BOTH);
    lose_both(&hardware);
    meeting.mute();
    wait(400);
    meeting.stop();
    let events: Vec<_> = events.collect();
    let [(_, end), (start, _)] = covered(&events, Track::System)[..] else {
        panic!("{events:?}");
    };
    assert!(start - end < Duration::from_millis(50), "{:?}", start - end);
}

#[test]
fn a_microphone_that_closes_slowly_does_not_lose_the_system_audio() {
    let hardware = Hardware::new();
    hardware.close_slowly(Track::Microphone, 1300);
    let (meeting, events) = hardware.meeting(&BOTH);
    wait(300);
    hardware.connect(Track::Microphone, 0.25);
    wait(1800);
    meeting.stop();
    let events: Vec<_> = events.collect();
    assert_eq!(covered(&events, Track::System).len(), 1);
    assert_eq!(whys(&events, Track::System), [Why::Stopped]);
}

#[test]
fn mute_releases_only_the_microphone_and_outlasts_a_pause() {
    let hardware = Hardware::new();
    let (meeting, events) = hardware.meeting(&BOTH);
    wait(200);
    meeting.mute();
    wait(200);
    assert_eq!(hardware.open(), [Track::System]);
    meeting.pause();
    wait(200);
    meeting.resume();
    wait(200);
    assert_eq!(hardware.open(), [Track::System]);
    meeting.unmute();
    wait(200);
    assert_eq!(hardware.open(), BOTH);
    meeting.stop();
    let events: Vec<_> = events.collect();
    assert_eq!(covered(&events, Track::Microphone).len(), 2);
    assert_eq!(
        whys(&events, Track::Microphone),
        [Why::Muted, Why::Paused, Why::Muted, Why::Stopped]
    );
    assert_eq!(covered(&events, Track::System).len(), 2);
}

#[test]
fn a_new_default_input_is_followed() {
    let hardware = Hardware::new();
    let (meeting, events) = hardware.meeting(&BOTH);
    wait(400);
    hardware.connect(Track::Microphone, 0.75);
    wait(700);
    meeting.stop();
    let events: Vec<_> = events.collect();
    let microphone = of(&events, Track::Microphone);
    let names = microphone.iter().filter_map(|event| match event {
        Event::On { input, .. } => Some(&**input),
        _ => None,
    });
    assert_eq!(names.collect::<Vec<_>>(), ["device 1", "device 3"]);
    assert_eq!(
        whys(&events, Track::Microphone),
        [Why::InputChanged, Why::Stopped]
    );
    let spans = covered(&events, Track::Microphone);
    assert!(spans[1].0 - spans[0].1 < Duration::from_millis(400));
    // The other track does not notice.
    assert_eq!(covered(&events, Track::System).len(), 1);
}

/// The open input goes on with the new rate, as Core Audio does. Read with the old one, its sound is
/// too fast and has holes, or it is too slow.
#[test]
fn a_new_sample_rate_never_mixes_with_the_old_one() {
    let hardware = Hardware::new();
    let (meeting, events) = hardware.meeting(&[Track::Microphone]);
    for slow in [true, false] {
        wait(400);
        hardware.0.lock().unwrap().slow = slow;
    }
    wait(400);
    meeting.stop();
    let events: Vec<_> = events.collect();
    let dropped = |event: &&Event| matches!(event, Event::Dropped { .. });
    assert_eq!(events.iter().filter(dropped).count(), 0, "{events:?}");
    assert_eq!(
        whys(&events, Track::Microphone),
        [Why::InputChanged, Why::InputChanged, Why::Stopped]
    );
    let spans = covered(&events, Track::Microphone);
    for pair in spans.windows(2) {
        let gap = pair[1].0 - pair[0].1;
        assert!(gap < Duration::from_millis(100), "{gap:?}");
    }
}

/// The system audio goes on, but as nothing or in pieces, while the user still hears the app.
#[test]
fn a_stuck_system_audio_is_opened_again_and_its_loss_is_reported() {
    recovers_after(0);
}

#[test]
fn a_new_tap_that_fails_once_is_tried_again_in_time_to_report_the_loss() {
    recovers_after(1);
}

fn recovers_after(refusals: usize) {
    let hardware = Hardware::new();
    hardware.0.lock().unwrap().playing = true;
    let (meeting, events) = hardware.meeting(&BOTH);
    wait(400);
    let stuck = HostTime::now();
    let opened = hardware.opened();
    {
        let mut state = hardware.0.lock().unwrap();
        state.working = opened + refusals + 1;
        state.refusals = refusals;
    }
    let tries = refusals as u64 + 1;
    wait(500 + 1400 * tries);
    assert_eq!(hardware.opened(), opened + refusals + 1);
    assert_eq!(hardware.open(), BOTH, "the old one is released");
    meeting.stop();
    let events: Vec<_> = events.collect();
    assert_eq!(covered(&events, Track::System).len(), 1);
    assert_eq!(whys(&events, Track::System), [Why::Stopped]);
    let sound = of(&events, Track::System);
    let dropped = sound.iter().filter_map(|event| match event {
        Event::Dropped { from, to, .. } => Some((*from, *to)),
        _ => None,
    });
    let [(from, to)] = dropped.collect::<Vec<_>>()[..] else {
        panic!("not one hole");
    };
    assert!(from.0.abs_diff(stuck.0) < 50_000_000, "{:?}", from - stuck);
    assert!(
        to - stuck < Duration::from_millis(100 + 1400 * tries),
        "{:?}",
        to - stuck
    );
    let silence = sound.iter().filter_map(|event| match event {
        Event::Audio(buffer) => Some(buffer.samples.iter().filter(|sample| **sample == 0.0)),
        _ => None,
    });
    assert!(silence.flatten().count() < 160, "a loss looks like silence");
}

#[test]
fn a_tap_that_still_closes_adds_nothing_to_the_next_one() {
    let hardware = Hardware::new();
    hardware.close_slowly(Track::System, 200);
    let (meeting, events) = hardware.meeting(&[Track::System]);
    wait(300);
    {
        let mut state = hardware.0.lock().unwrap();
        (state.playing, state.working) = (true, usize::MAX);
    }
    // Both have only zeros. The sound comes back too late for a loss.
    hardware.wait_for_close();
    wait(80);
    let back = HostTime::now();
    // Only the new one hears it.
    let new = hardware.opened();
    hardware.0.lock().unwrap().working = new;
    wait(500);
    meeting.stop();
    let events: Vec<_> = events.collect();
    assert_eq!(covered(&events, Track::System).len(), 1);
    let loud = events.iter().find_map(|event| match event {
        Event::Audio(buffer) if buffer.end() > back => {
            let first = buffer.samples.iter().position(|sample| *sample > 0.4)?;
            Some(buffer.at + Duration::from_micros(first as u64 * 1_000_000 / 16_000))
        }
        _ => None,
    });
    let late = loud.expect("the sound never came back") - back;
    assert!(late < Duration::from_millis(30), "{late:?}");
}

#[test]
fn sound_after_a_pause_does_not_undo_the_silence_before_it() {
    let hardware = Hardware::new();
    hardware.close_slowly(Track::Microphone, 150);
    let (meeting, events) = hardware.meeting(&BOTH);
    wait(300);
    let opened = hardware.opened();
    {
        let mut state = hardware.0.lock().unwrap();
        (state.playing, state.working) = (true, usize::MAX);
    }
    while hardware.opened() == opened {
        wait(1);
    }
    wait(15);
    let paused = HostTime::now();
    meeting.pause();
    // So that no buffer has sound from both sides of the pause.
    wait(12);
    hardware.0.lock().unwrap().working = 0;
    wait(400);
    meeting.stop();
    let events: Vec<_> = events.collect();
    let [(_, end)] = covered(&events, Track::System)[..] else {
        panic!("{events:?}");
    };
    assert!(
        paused - end < Duration::from_millis(30),
        "{:?} early",
        paused - end
    );
}

#[test]
fn a_system_audio_with_cuts_is_opened_again() {
    let hardware = Hardware::new();
    let (meeting, events) = hardware.meeting(&[Track::System]);
    wait(400);
    {
        let mut state = hardware.0.lock().unwrap();
        (state.playing, state.cuts) = (true, true);
        state.working = state.opened + 1;
    }
    wait(1000);
    assert_eq!(hardware.opened(), 2);
    assert_eq!(hardware.open(), [Track::System]);
    meeting.stop();
    let events: Vec<_> = events.collect();
    assert_eq!(covered(&events, Track::System).len(), 1);
    let is_dropped = |event: &Event| matches!(event, Event::Dropped { .. });
    assert!(!events.iter().any(is_dropped), "the change left a hole");
}

#[test]
fn a_real_silence_is_looked_at_less_and_less() {
    let hardware = Hardware::new();
    hardware.connect(Track::System, 0.0);
    let (meeting, events) = hardware.meeting(&[Track::System]);
    wait(1500);
    assert_eq!(hardware.opened(), 1, "nothing plays");
    hardware.0.lock().unwrap().playing = true;
    wait(4500);
    // After 1 s and 2 s more.
    assert_eq!(hardware.opened(), 3);
    meeting.stop();
    let events: Vec<_> = events.collect();
    assert_eq!(covered(&events, Track::System).len(), 1);
    let is_dropped = |event: &Event| matches!(event, Event::Dropped { .. });
    assert!(!events.iter().any(is_dropped), "a new tap costs nothing");
}

#[test]
fn a_lost_input_is_reported_once_and_comes_back() {
    let hardware = Hardware::new();
    let (meeting, events) = hardware.meeting(&BOTH);
    wait(300);
    hardware.disconnect(Track::Microphone);
    wait(2600);
    assert_eq!(hardware.open(), [Track::System]);
    assert!(
        (2..=5).contains(&(hardware.opened() - 2)),
        "it keeps trying"
    );
    hardware.connect(Track::Microphone, 0.25);
    wait(1500);
    meeting.stop();
    let events: Vec<_> = events.collect();
    let lost = Why::Lost("device 1 was disconnected".into());
    assert_eq!(whys(&events, Track::Microphone), [lost, Why::Stopped]);
    assert_eq!(covered(&events, Track::Microphone).len(), 2);
    assert_eq!(covered(&events, Track::System).len(), 1);
}

#[test]
fn an_input_that_goes_quiet_without_an_error_is_lost() {
    let hardware = Hardware::new();
    let (meeting, events) = hardware.meeting(&[Track::Microphone]);
    wait(300);
    hardware.stall(true);
    wait(1600);
    hardware.stall(false);
    wait(600);
    meeting.stop();
    let events: Vec<_> = events.collect();
    let lost = Why::Lost("device 1 stopped sending sound".into());
    assert_eq!(whys(&events, Track::Microphone), [lost, Why::Stopped]);
    assert_eq!(covered(&events, Track::Microphone).len(), 2);
}

#[test]
fn a_short_loss_is_a_dropped_part() {
    let hardware = Hardware::new();
    let (meeting, events) = hardware.meeting(&[Track::System]);
    wait(300);
    hardware.stall(true);
    wait(400);
    hardware.stall(false);
    wait(300);
    meeting.stop();
    let events: Vec<_> = events.collect();
    assert_eq!(covered(&events, Track::System).len(), 1);
    let dropped = events.iter().filter_map(|event| match event {
        Event::Dropped { from, to, .. } => Some(*to - *from),
        _ => None,
    });
    let dropped: Vec<_> = dropped.collect();
    let [time] = dropped[..] else {
        panic!("{dropped:?}");
    };
    assert!((350..=600).contains(&time.as_millis()), "{time:?}");
}

#[test]
fn a_meeting_starts_without_a_microphone() {
    let hardware = Hardware::new();
    hardware.disconnect(Track::Microphone);
    let (meeting, events) = hardware.meeting(&BOTH);
    wait(300);
    meeting.stop();
    let events: Vec<_> = events.collect();
    let lost = Why::Lost("nothing is connected".into());
    assert_eq!(whys(&events, Track::Microphone), [lost, Why::Stopped]);
    assert_eq!(covered(&events, Track::System).len(), 1);
}

#[test]
fn a_long_silence_is_reported_until_something_is_heard() {
    let hardware = Hardware::new();
    hardware.connect(Track::System, 0.0);
    let (meeting, events) = hardware.meeting(&[Track::System]);
    wait(10_500);
    hardware.0.lock().unwrap().open[0].level = 0.5;
    wait(400);
    meeting.stop();
    let events: Vec<_> = events
        .filter(|event| !matches!(event, Event::Audio(_)))
        .collect();
    let [
        Event::On { at: on, .. },
        Event::Silent { since, .. },
        Event::Heard { at, .. },
        Event::Off { .. },
    ] = events[..]
    else {
        panic!("{events:?}");
    };
    assert_eq!(on, since);
    assert!(at - since >= Duration::from_secs(10));
}

/// Nobody reads the events, as when a disk is stuck.
#[test]
fn a_reader_that_is_stuck_costs_sound_and_not_memory() {
    struct Flood(Option<Sink>);
    impl Inputs for Flood {
        fn current(&mut self, _: Track) -> Option<u64> {
            Some(0)
        }

        fn open(&mut self, _: Track, sink: Sink) -> Result<Opened> {
            // Two minutes at once, in the past so that they are over when the meeting stops.
            let start = HostTime::now();
            for second in 0..120 {
                sink.hear(start + Duration::from_secs(second), vec![0.5; 16_000]);
            }
            Ok(Opened {
                name: "flood".into(),
                rate: 16_000,
                guard: Box::new(self.0.take()),
            })
        }

        fn is_playing(&mut self) -> bool {
            false
        }
    }
    let (meeting, events) = Meeting::start(Box::new(Flood(None)), &[Track::System]);
    wait(500);
    drop(meeting);
    let mut heard = Duration::ZERO;
    let mut lost = Vec::new();
    for event in events {
        match event {
            Event::Audio(buffer) => heard += buffer.end() - buffer.at,
            Event::Dropped { from, to, .. } => lost.push(to - from),
            _ => {}
        }
    }
    assert!((59..=60).contains(&heard.as_secs()), "{heard:?}");
    let [lost] = lost[..] else {
        panic!("{lost:?}");
    };
    assert!((heard + lost).as_secs() >= 119, "{lost:?}");
}
