//! The speaker analysis with the real model, which is in `~/.cache/rym-test-models` or at
//! `RYM_SPEAKER_MODEL`: `cargo test --release --test speakers -- --ignored`.

use std::path::PathBuf;
use std::process::Command;

use rym::audio::Clip;
use rym::speakers::{Analysis, Analyzer, Network, Place};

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
    let file = std::env::temp_dir().join(format!("rym-{voice}-{}.wav", std::process::id()));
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
#[test]
#[ignore = "needs the speaker model"]
fn finds_the_same_speakers_however_the_audio_comes() {
    let network = Network::load(&model()).unwrap();
    let mut tracks = [Vec::new(), Vec::new()];
    // Longer than what the network hears at once.
    for _ in 0..4 {
        let there = say(
            "Daniel",
            "The new version goes out on Thursday, unless the tests find more.",
        );
        let here = say(
            "Karen",
            "That is fine for me. I need one more day to finish my part of it.",
        );
        tracks[0].extend(there.iter().map(|sample| sample * 0.2));
        tracks[0].extend(&here);
        tracks[1].extend(&there);
        tracks[1].extend(here.iter().map(|_| 0.0));
    }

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
