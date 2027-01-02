//! A meeting with the inputs of this computer. `scripts/linux-sound-test.sh` runs it on a sound server of
//! its own, where a microphone hears what the default output plays.
#![cfg(target_os = "linux")]

use std::process::Command;
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use rym::meeting::{self, Devices, Event, HostTime, Meeting, Track, Why};

const TRACKS: [Track; 2] = [Track::Microphone, Track::System];

fn pactl(arguments: &[&str]) {
    let done = Command::new("pactl").args(arguments).output().unwrap();
    assert!(done.status.success(), "pactl {arguments:?}: {done:?}");
}

/// The first event that `wanted` takes, or a panic after some seconds.
fn next<T>(events: &Receiver<Event>, mut wanted: impl FnMut(Event) -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        let left = Duration::from_secs(8).saturating_sub(started.elapsed());
        let event = events.recv_timeout(left).expect("it took too long");
        if let Some(found) = wanted(event) {
            return found;
        }
    }
}

/// When each track first hears something loud.
fn heard(events: &Receiver<Event>) -> [HostTime; 2] {
    let mut heard = [None; 2];
    next(events, |event| {
        if let Event::Audio(buffer) = event
            && let Some(loud) = buffer.samples.iter().position(|sample| sample.abs() > 0.1)
        {
            let track = TRACKS.iter().position(|track| *track == buffer.track)?;
            let at = buffer.at + Duration::from_secs_f64(loud as f64 / 16_000.0);
            heard[track].get_or_insert(at);
        }
        Some([heard[0]?, heard[1]?])
    })
}

#[test]
#[ignore = "needs the sound server of scripts/linux-sound-test.sh"]
fn a_meeting_hears_the_microphone_and_what_plays() {
    let devices = Devices {
        microphone: Box::new(|| None),
    };
    let (meeting, recorded) = Meeting::start(Box::new(devices), &TRACKS);
    let (sender, events) = channel();
    thread::spawn(move || recorded.for_each(|event| drop(sender.send(event))));
    let mut names = Vec::new();
    next(&events, |event| {
        if let Event::On { input, .. } = event {
            names.push(input);
        }
        (names.len() == 2).then_some(())
    });
    assert!(names.iter().any(|name| name == "System audio"), "{names:?}");

    let play = || {
        Command::new("paplay")
            .arg("tests/fixtures/meeting.wav")
            .spawn()
            .unwrap()
    };
    let mut player = play();
    let [microphone, system] = heard(&events);
    let apart = (microphone - system).max(system - microphone);
    eprintln!("the tracks are {apart:?} apart");
    assert!(apart < Duration::from_millis(60));
    player.wait().unwrap();
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(event, Event::Dropped { .. }), "{event:?}");
    }

    // A dictation mutes the output meanwhile.
    pactl(&["set-sink-mute", "@DEFAULT_SINK@", "1"]);
    let mut player = play();
    next(&events, |event| match event {
        Event::Audio(buffer) => {
            (buffer.track == Track::System && buffer.peak() > 0.1).then_some(())
        }
        _ => None,
    });
    player.wait().unwrap();
    pactl(&["set-sink-mute", "@DEFAULT_SINK@", "0"]);

    // The user connects headphones.
    pactl(&["load-module", "module-null-sink", "sink_name=headphones"]);
    pactl(&["set-default-sink", "headphones"]);
    next(&events, |event| match event {
        Event::On {
            track: Track::System,
            ..
        } => Some(()),
        _ => None,
    });
    pactl(&["set-default-sink", "room"]);

    // The microphone is unplugged.
    pactl(&["unload-module", "module-remap-source"]);
    next(&events, |event| match event {
        Event::Off {
            track: Track::Microphone,
            why: Why::Lost(_),
            ..
        } => Some(()),
        _ => None,
    });

    meeting.stop();
    let mut stopped = 0;
    while let Ok(event) = events.recv_timeout(Duration::from_secs(3)) {
        stopped += usize::from(matches!(
            event,
            Event::Off {
                why: Why::Stopped,
                ..
            }
        ));
    }
    assert!(stopped >= 1);
}

#[test]
#[ignore = "needs the sound server of scripts/linux-sound-test.sh"]
fn the_system_says_which_app_has_a_call() {
    let run = |program: &str, device: &str, file: &str| {
        let mut command = Command::new(program);
        command.args([
            "--raw",
            "--property=application.process.binary=rym-test-call",
            &format!("--device={device}"),
        ]);
        command.arg(file).spawn().unwrap()
    };
    let wait = |expected: Option<(bool, bool)>| {
        for _ in 0..100 {
            let now = meeting::audio_users().into_iter();
            let now = now.filter(|user| user.app == "rym-test-call");
            let both = now.fold(None, |both: Option<(bool, bool)>, user| {
                let (input, output) = both.unwrap_or_default();
                Some((input || user.input, output || user.output))
            });
            if both == expected {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("it does not become {expected:?}");
    };
    wait(None);
    let mut speaker = run("paplay", "room", "/dev/zero");
    wait(Some((false, true)));
    let mut microphone = run("parecord", "room.monitor", "/dev/null");
    wait(Some((true, true)));
    speaker.kill().unwrap();
    wait(Some((true, false)));
    microphone.kill().unwrap();
    wait(None);
    for mut ended in [speaker, microphone] {
        ended.wait().unwrap();
    }
}
