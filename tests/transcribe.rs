use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use rym::audio::Clip;
use rym::transcribe::{Reading, Transcriber};

const EXPECTED: &str = include_str!("fixtures/meeting.txt");

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/meeting.wav")
}

fn rym_transcribe(args: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rym"))
        .arg("transcribe")
        .args(args)
        .output()
        .unwrap()
}

fn transcript(wav: &Path) -> String {
    let output = rym_transcribe(&[wav]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    String::from_utf8(output.stdout).unwrap()
}

fn write_wav(name: &str, channels: u16, rate: u32, samples: &[f32]) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let spec = hound::WavSpec {
        channels,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::create(&path, spec).unwrap();
    for &sample in samples {
        writer.write_sample(sample).unwrap();
    }
    writer.finalize().unwrap();
    path
}

fn noise(seconds: usize, level: f32) -> Vec<f32> {
    let mut state = 1u32;
    (0..seconds * Clip::RATE as usize)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state as f32 / u32::MAX as f32 * 2.0 - 1.0) * level
        })
        .collect()
}

#[test]
fn stdout_is_exactly_the_spoken_text() {
    assert_eq!(transcript(&fixture()), EXPECTED);
}

#[test]
fn stereo_48_khz_gives_the_same_text() {
    let clip = Clip::from_wav(&fixture()).unwrap();
    let mut stereo = Vec::new();
    for pair in clip.samples().windows(2) {
        for step in 0..3 {
            stereo.push(pair[0] + (pair[1] - pair[0]) * step as f32 / 3.0);
            stereo.push(0.0);
        }
    }
    assert_eq!(
        transcript(&write_wav("stereo48.wav", 2, 48_000, &stereo)),
        EXPECTED
    );
}

#[test]
fn silence_and_room_noise_give_no_text() {
    let mut thump = noise(1, 0.001);
    for (i, sample) in thump[8000..9000].iter_mut().enumerate() {
        *sample += 0.3 * (i as f32 * 0.035).sin() * (-(i as f32) / 300.0).exp();
    }
    for (name, samples) in [
        ("silence.wav", vec![0.0; 5 * Clip::RATE as usize]),
        ("empty.wav", vec![]),
        ("noise.wav", noise(5, 0.01)),
        ("thump.wav", thump),
    ] {
        assert_eq!(
            transcript(&write_wav(name, 1, Clip::RATE, &samples)),
            "\n",
            "{name}"
        );
    }
}

#[test]
fn quiet_speech_is_not_mistaken_for_silence() {
    let clip = Clip::from_wav(&fixture()).unwrap();
    let quiet: Vec<f32> = clip
        .samples()
        .iter()
        .zip(noise(5, 0.0005))
        .map(|(speech, noise)| speech * 0.02 + noise)
        .collect();
    assert_eq!(
        transcript(&write_wav("quiet.wav", 1, Clip::RATE, &quiet)),
        EXPECTED
    );
}

#[test]
fn a_missing_model_says_how_to_get_it() {
    let output = rym_transcribe(&[
        &fixture(),
        "--model".as_ref(),
        "/nonexistent/ggml-tiny.bin".as_ref(),
    ]);
    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("curl -L"), "{stderr}");
    assert!(stderr.contains("/resolve/main/ggml-tiny.bin"), "{stderr}");
}

#[test]
fn a_cut_off_model_fails_cleanly() {
    let model = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cut-off.bin");
    // A clone on APFS, so it takes no time and no space.
    std::fs::copy(rym::transcribe::default_model().unwrap(), &model).unwrap();
    let file = std::fs::File::options().write(true).open(&model).unwrap();
    file.set_len(file.metadata().unwrap().len() - 1).unwrap();
    let output = rym_transcribe(&[&fixture(), "--model".as_ref(), &model]);
    std::fs::remove_file(&model).unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("the file is incomplete"), "{stderr}");
}

#[test]
fn live_text_does_not_change_the_text_of_a_complete_clip() {
    let model = rym::transcribe::default_model().unwrap();
    let mut transcriber = Transcriber::load(&model).unwrap();
    let clip = Clip::from_wav(&fixture()).unwrap();
    let live = transcriber.read(clip.samples(), Reading::Provisional, &|| false);
    let live = live.unwrap();
    assert!(live[0].text.to_lowercase().contains("moved to thursday"));
    let length = Duration::from_secs_f32(clip.seconds() + 0.1);
    assert!(live[0].start < live[0].end && live[0].end <= length);

    let stopped = transcriber.read(clip.samples(), Reading::Stable, &|| true);
    assert_eq!(stopped.unwrap_err().to_string(), "stopped");
    assert_eq!(transcriber.transcribe(&clip).unwrap(), EXPECTED.trim_end());
}

#[test]
fn a_sentence_is_read_as_often_as_it_was_said() {
    let model = rym::transcribe::default_model().unwrap();
    let mut transcriber = Transcriber::load(&model).unwrap();
    let wav = fixture().with_file_name("good-morning.wav");
    let once = Clip::from_wav(&wav).unwrap();
    for times in 1..=2 {
        let samples = once.samples().repeat(times);
        let segments = transcriber.read(&samples, Reading::Everything, &|| false);
        let text: Vec<_> = segments.unwrap().into_iter().map(|one| one.text).collect();
        let heard = text
            .join(" ")
            .to_lowercase()
            .matches("good morning")
            .count();
        assert_eq!(heard, times, "{text:?}");
    }
}

#[test]
fn a_long_reading_does_not_depend_on_those_before_it() {
    let model = rym::transcribe::default_model().unwrap();
    let mut transcriber = Transcriber::load(&model).unwrap();
    let meeting = Clip::from_wav(&fixture()).unwrap();
    let morning = Clip::from_wav(&fixture().with_file_name("good-morning.wav")).unwrap();
    let mut read = |parts: &[&Clip]| {
        let samples: Vec<&[f32]> = parts.iter().map(|part| part.samples()).collect();
        let segments = transcriber.read(&samples.concat(), Reading::Everything, &|| false);
        segments.unwrap()
    };
    // 14 s, which needs all of the encoder, and 9 s.
    let long = [&morning, &meeting, &morning, &meeting];
    let first = read(&long);
    read(&[&meeting, &morning, &morning]);
    assert_eq!(read(&long), first);
    let text: Vec<_> = first.iter().map(|one| one.text.to_lowercase()).collect();
    let text = text.join(" ");
    for words in ["good morning", "moved to thursday"] {
        assert_eq!(text.matches(words).count(), 2, "{text}");
    }
}
