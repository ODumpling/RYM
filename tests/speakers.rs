//! The speaker analysis with the real model, which is in `~/.cache/rym-test-models` or at
//! `RYM_SPEAKER_MODEL`: `cargo test --release --test speakers -- --ignored`.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use rym::archive::{Archive, Ended, Recorder};
use rym::audio::Clip;
use rym::meeting::{Buffer, Event, HostTime, Track};
use rym::speakers::{self, Analysis, Analyzer, Network, Place};

fn model() -> PathBuf {
    std::env::var_os("RYM_SPEAKER_MODEL").map_or_else(
        || {
            let home = std::env::home_dir().unwrap();
            home.join(".cache/rym-test-models/Nemotron-3-Diarization.q8_0.gguf")
        },
        PathBuf::from,
    )
}

fn say(voice: &str, text: &str) -> Vec<f32> {
    // Two tests can want the same voice at the same time.
    static FILES: AtomicU32 = AtomicU32::new(0);
    let number = FILES.fetch_add(1, Ordering::Relaxed);
    let file = std::env::temp_dir().join(format!("rym-voice-{}-{number}.wav", std::process::id()));
    let format = ["--file-format=WAVE", "--data-format=LEI16@16000"];
    let mut say = Command::new("say");
    let say = say.args(["-v", voice]).args(format).arg("-o").arg(&file);
    assert!(say.arg(text).status().unwrap().success());
    let clip = Clip::from_wav(&file).unwrap();
    std::fs::remove_file(file).unwrap();
    clip.samples().to_vec()
}

fn analyze(network: &Network, [microphone, system]: &[Vec<f32>; 2], piece: usize) -> Analysis {
    let mut analyzer = Analyzer::new(network).unwrap();
    for (microphone, system) in microphone.chunks(piece).zip(system.chunks(piece)) {
        analyzer.feed(microphone, system);
    }
    analyzer.finish()
}

/// A call on loudspeakers: the microphone hears the user, and the other one too.
fn call(rounds: usize) -> [Vec<f32>; 2] {
    let there = say(
        "Daniel",
        "The new version goes out on Thursday, unless the tests find more.",
    );
    let here = say(
        "Karen",
        "That is fine for me. I need one more day to finish my part of it.",
    );
    let mut tracks = [Vec::new(), Vec::new()];
    for _ in 0..rounds {
        tracks[0].extend(there.iter().map(|sample| sample * 0.2));
        tracks[0].extend(&here);
        tracks[1].extend(&there);
        tracks[1].extend(here.iter().map(|_| 0.0));
    }
    tracks
}

#[test]
#[ignore = "needs the speaker model"]
fn finds_the_same_speakers_however_the_audio_comes() {
    let network = Network::load(&model()).unwrap();
    // Longer than what the network hears at once.
    let tracks = call(4);

    let analysis = analyze(&network, &tracks, 16_000);
    let places: Vec<Place> = analysis
        .speakers
        .iter()
        .map(|speaker| speaker.place)
        .collect();
    assert_eq!(places, [Place::There, Place::Here]);
    assert_eq!(analyze(&network, &tracks, 1_234), analysis);
    assert_eq!(analyze(&network, &tracks, usize::MAX), analysis);

    // Without the end, it finds the same people at the start.
    let half = tracks
        .clone()
        .map(|track| track[..track.len() / 2].to_vec());
    let half = analyze(&network, &half, 16_000);
    assert_eq!(half.speakers, analysis.speakers);
}

/// The files of a meeting have whole numbers and gaps, but give the same speakers. The audio stops
/// when somebody else needs the Mac.
#[test]
#[ignore = "needs the speaker model"]
fn finds_the_speakers_of_a_saved_meeting() {
    let network = Network::load(&model()).unwrap();
    let tracks = call(2);
    let folder = std::env::temp_dir().join(format!("rym-saved-speakers-{}", std::process::id()));
    let start = HostTime(9_000_000_000);
    let mut recorder = Recorder::new(Archive::new(folder.clone()).create().unwrap(), start);
    for (track, samples) in [Track::Microphone, Track::System].into_iter().zip(&tracks) {
        for (index, buffer) in samples.chunks(1600).enumerate() {
            recorder
                .on(&Event::Audio(Buffer {
                    track,
                    at: start + Duration::from_millis(index as u64 * 100),
                    samples: buffer.to_vec(),
                }))
                .unwrap();
        }
    }
    let length = Duration::from_secs_f64(tracks[0].len() as f64 / 16_000.0);
    let record = recorder.end(start + length, Ended::Stopped).unwrap();

    let found = speakers::find(&record, &network, &mut |_| true).unwrap();
    let found = found.unwrap();
    let expected = analyze(&network, &tracks, 16_000);
    assert_eq!(found.speakers, expected.speakers);
    assert_eq!(found.turns.len(), expected.turns.len());
    for (turn, expected) in found.turns.iter().zip(&expected.turns) {
        assert_eq!(turn.speaker, expected.speaker);
        let off = turn.start.abs_diff(expected.start) + turn.end.abs_diff(expected.end);
        assert!(off < Duration::from_millis(100), "{turn:?}, {expected:?}");
    }

    let mut heard = Duration::ZERO;
    let stopped = speakers::find(&record, &network, &mut |time| {
        heard = time;
        time < Duration::from_secs(3)
    });
    assert_eq!(stopped.unwrap(), None);
    assert_eq!(heard, Duration::from_secs(3));
    std::fs::remove_dir_all(folder).unwrap();
}
