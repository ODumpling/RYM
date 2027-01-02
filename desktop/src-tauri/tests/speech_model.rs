//! The speech models that run in the helper process, as the app uses them.
//!
//! The ignored tests need the models, see "Tests" in README.md.

#[path = "../src/process.rs"]
#[allow(dead_code)]
mod process;
#[path = "../src/speech/mod.rs"]
#[allow(dead_code)]
mod speech;

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use rym::archive::{Archive, Ended, Heard, Recorder, Step, Transcript};
use rym::audio::Clip;
use rym::live::Live;
use rym::meeting::{Buffer, Event, HostTime, Track};
use rym::transcribe::{Language, Reading};
use speech::Speech;

const PROGRAM: &str = env!("CARGO_BIN_EXE_rym-speech-model");
const EXPECTED: &str = include_str!("../../../tests/fixtures/meeting.txt");

/// A minute of speech, without words that can be written in two ways.
const STORY: &str = "Last week I went to the coast with two friends from college. We rented a small house \
    near the harbor and cooked dinner every night. On the second day it rained, so we visited the old \
    lighthouse and talked to the keeper, who has lived there for most of his life. He told us about a \
    storm that sank four fishing boats. After that we bought bread, cheese and a bottle of wine, and \
    walked back along the beach. My friend found a green glass float in the sand, which she gave to her \
    daughter. The next morning the sky was clear, and we hired a boat to see the seals on the northern \
    island. The engine stopped twice, but the captain fixed it with a piece of wire and a lot of \
    patience. In the evening we played cards until midnight, and nobody remembered who had won. On the \
    last day we cleaned the house, returned the keys to the owner, and promised to come back next summer \
    with more people and better coats. The train home was late by almost an hour, which gave us time to \
    write letters to our parents. I am still tired, but I would do the whole trip again tomorrow if \
    somebody asked me.";

/// A file or folder that is deleted at the end of the test.
struct Temporary(PathBuf);

impl Temporary {
    fn path(name: &str) -> Self {
        let name = format!("rym-{}-{name}", std::process::id());
        Self(std::env::temp_dir().join(name))
    }

    fn file(name: &str, content: &[u8]) -> Self {
        let file = Self::path(name);
        fs::write(&file.0, content).unwrap();
        file
    }

    fn script(name: &str, script: &str) -> Self {
        let file = Self::file(name, format!("#!/bin/sh\n{script}\n").as_bytes());
        let allow = Command::new("/bin/chmod").arg("+x").arg(&file.0).status();
        assert!(allow.unwrap().success());
        file
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn load(path: &Path) -> anyhow::Result<Speech> {
    Speech::load(Path::new(PROGRAM), path, Language::English)
}

/// Why it does not load. The check without loading must say the same.
fn problem(path: &Path) -> String {
    let checked = format!("{:#}", speech::check(path).unwrap_err());
    let loaded = format!("{:#}", load(path).err().unwrap());
    assert!(loaded.starts_with(&checked), "{loaded} / {checked}");
    loaded
}

/// A GGUF file of this kind, without tensors.
fn gguf(kind: &str) -> Vec<u8> {
    let mut file = b"GGUF".to_vec();
    file.extend(3u32.to_le_bytes());
    file.extend(0u64.to_le_bytes());
    file.extend(1u64.to_le_bytes());
    for (number, text) in [(None, "general.architecture"), (Some(8u32), kind)] {
        file.extend(number.iter().flat_map(|number| number.to_le_bytes()));
        file.extend((text.len() as u64).to_le_bytes());
        file.extend(text.as_bytes());
    }
    file.resize(file.len().next_multiple_of(32), 0);
    file
}

#[test]
fn says_why_a_file_is_not_a_usable_model() {
    let parakeet = gguf("parakeet");
    for (name, content, expected) in [
        ("empty", &b""[..], "not a whisper.cpp model"),
        ("text", b"good morning", "not a whisper.cpp model"),
        ("whisper", b"lmgg and more", "incomplete, damaged"),
        ("magic", b"GGUF", "incomplete, damaged"),
        (
            "cut",
            &parakeet[..parakeet.len() - 1],
            "incomplete, damaged",
        ),
        ("chat", &gguf("llama"), "models of the kind “llama”"),
    ] {
        let file = Temporary::file(name, content);
        let problem = problem(&file.0);
        assert!(problem.contains(expected), "{name}: {problem}");
    }
    assert!(load(Path::new("/nowhere/model.gguf")).is_err());

    // Only the runtime sees what this one is missing.
    let hollow = Temporary::file("hollow", &parakeet);
    speech::check(&hollow.0).unwrap();
    let problem = load(&hollow.0).err().unwrap();
    assert_eq!(
        problem.root_cause().to_string(),
        "the file is damaged or not supported"
    );
}

#[test]
fn survives_a_helper_that_ends_or_says_nothing() {
    let model = Temporary::file("model", &gguf("parakeet"));
    let load = |program: &Path| Speech::load(program, &model.0, Language::English);
    for program in ["/nowhere", "/usr/bin/true", "/bin/cat"] {
        let problem = load(Path::new(program)).err().unwrap();
        assert_eq!(
            problem.root_cause().to_string(),
            "the speech model stopped unexpectedly",
            "{program}"
        );
    }

    let speech = meeting();
    let ends = Temporary::script("ends", "read -r line; echo '\"Loaded\"'");
    let problem = load(&ends.0).unwrap().transcribe(&speech).unwrap_err();
    assert_eq!(problem.to_string(), "the speech model stopped unexpectedly");

    let mute = "read -r line; echo '\"Loaded\"'; /bin/cat >/dev/null";
    let mute = Temporary::script("mute", mute);
    let mut mute = load(&mute.0).unwrap();
    let start = Instant::now();
    let stop = || start.elapsed() > Duration::from_millis(100);
    let read = mute.read(speech.samples(), Reading::Everything, &stop);
    assert_eq!(read.unwrap_err().to_string(), "stopped");
    assert!(start.elapsed() < Duration::from_secs(5));
}

fn models() -> [PathBuf; 3] {
    let folder = std::env::var_os("RYM_SPEECH_MODELS").map_or_else(
        || std::env::home_dir().unwrap().join(".cache/rym-test-models"),
        PathBuf::from,
    );
    [
        "parakeet-tdt-0.6b-v3-Q8_0.gguf",
        "cohere-transcribe-03-2026-Q4_K_M.gguf",
        "cohere-transcribe-2.0-Q4_K_M.gguf",
    ]
    .map(|name| folder.join(name))
}

/// Cohere Transcribe 1 does not.
fn knows_times(model: &Path) -> bool {
    !model.ends_with("cohere-transcribe-03-2026-Q4_K_M.gguf")
}

fn meeting() -> Clip {
    let wav = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/meeting.wav");
    Clip::from_wav(&wav).unwrap()
}

fn story() -> Clip {
    let wav = Temporary::path("story.wav");
    let mut say = Command::new("say");
    say.args(["-v", "Samantha", "--file-format=WAVE"]);
    say.args(["--data-format=LEI16@16000", "-o"]).arg(&wav.0);
    assert!(say.arg(STORY).status().unwrap().success());
    Clip::from_wav(&wav.0).unwrap()
}

fn seconds(samples: usize) -> Duration {
    Duration::from_secs_f64(samples as f64 / f64::from(Clip::RATE))
}

fn words(text: &str) -> Vec<String> {
    let words = text.split(|c: char| !c.is_alphanumeric());
    let words = words.filter(|word| !word.is_empty());
    words.map(str::to_lowercase).collect()
}

/// Fails if words of the story are missing, or if there are others. A model can hear one differently.
fn assert_is_story(heard: &str) {
    let (said, heard) = (words(STORY), words(heard));
    // Each word that was said, looked for shortly after the one before it.
    let mut rest = heard.iter();
    let missing = said.iter().filter(|word| {
        let at = rest.clone().take(5).position(|heard| heard == *word);
        at.and_then(|at| rest.nth(at)).is_none()
    });
    let missing: Vec<_> = missing.collect();
    println!(
        "{} of {} words missing: {missing:?}",
        missing.len(),
        said.len()
    );
    assert!(missing.len() <= 3, "{heard:?}");
    assert!(heard.len() <= said.len() + 3, "{heard:?}");
}

#[test]
#[ignore = "needs the models"]
fn dictations_keep_every_word_and_silence_has_none() {
    let (meeting, story) = (meeting(), story());
    assert!(story.seconds() > 50.0);
    for model in models() {
        println!("{}", model.display());
        let mut speech = load(&model).unwrap();
        let mut times = Vec::new();
        for _ in 0..9 {
            let start = Instant::now();
            assert_eq!(speech.transcribe(&meeting).unwrap(), EXPECTED.trim_end());
            times.push(start.elapsed());
        }
        times.sort();
        println!("{:?}, from {:?} to {:?}", times[4], times[0], times[8]);
        let start = Instant::now();
        let text = speech.transcribe(&story).unwrap();
        println!("{:?} for {} s", start.elapsed(), story.seconds());
        assert_is_story(&text);

        // The key can be released in the middle of a word.
        for end in (1000..2500).step_by(100) {
            let short = &meeting.samples()[..end * 16];
            let short = Clip::from_interleaved(short, 1, Clip::RATE).unwrap();
            let text = speech.transcribe(&short).unwrap().to_lowercase();
            assert!(text.contains("meet"), "{end} ms: {text}");
        }

        let silence = Clip::from_interleaved(&[0.0; 48_000], 1, Clip::RATE).unwrap();
        assert_eq!(speech.transcribe(&silence).unwrap(), "");
    }
}

#[test]
#[ignore = "needs the models"]
fn shows_words_while_somebody_speaks() {
    let clip = meeting();
    for model in models() {
        println!("{}", model.display());
        let mut speech = load(&model).unwrap();
        println!("a pass takes {:?}", speech.prepare_live(&|| false).unwrap());
        let mut live = Live::default();
        let mut stable = Vec::new();
        let mut shown = Vec::new();
        for (number, samples) in clip.samples().chunks(Live::PIECE).enumerate() {
            let at = seconds(number * Live::PIECE);
            let read = |samples: &[f32]| speech.read(samples, Reading::Stable, &|| false);
            stable.extend(live.feed(at, samples, read).unwrap().stable);
            let read = |samples: &[f32]| speech.read(samples, Reading::Provisional, &|| false);
            let provisional = live.provisional(read).unwrap();
            shown.push(provisional.iter().map(|one| one.text.clone()).collect());
        }
        let read = |samples: &[f32]| speech.read(samples, Reading::Stable, &|| false);
        stable.extend(live.finish(read).unwrap().stable);
        println!("{shown:?}\n{stable:?}");
        let half: Vec<String> = shown.swap_remove(shown.len() / 2);
        let half = half.join(" ").to_lowercase();
        assert!(half.contains("meeting moved to"), "{half}");
        let text: Vec<_> = stable.iter().map(|one| one.text.as_str()).collect();
        assert_eq!(words(&text.join(" ")), words(EXPECTED));
        let end = seconds(clip.samples().len());
        assert!(
            stable
                .iter()
                .all(|one| one.start < one.end && one.end <= end)
        );
    }
}

#[test]
#[ignore = "needs the models"]
fn writes_the_transcript_of_a_meeting() {
    const START: HostTime = HostTime(5_000_000_000);
    let (meeting, story) = (meeting(), story());
    for model in models() {
        println!("{}", model.display());
        let folder = Temporary::path("meetings");
        let archive = Archive::new(folder.0.clone());
        let mut recorder = Recorder::new(archive.create().unwrap(), START);
        let tracks = [(Track::Microphone, &story), (Track::System, &meeting)];
        for first in (0..story.samples().len()).step_by(1600) {
            for (track, clip) in tracks {
                if let Some(samples) = clip.samples().get(first..) {
                    let samples = samples[..samples.len().min(1600)].to_vec();
                    let at = START + seconds(first);
                    let buffer = Buffer { track, at, samples };
                    recorder.on(&Event::Audio(buffer)).unwrap();
                }
            }
        }
        let end = START + seconds(story.samples().len());
        let record = recorder.end(end, Ended::Stopped).unwrap();

        let mut speech = load(&model).unwrap();
        let mut transcript = Transcript::new(record);
        let mut read = |samples: &[f32]| {
            let segments = speech.read(samples, Reading::Everything, &|| false)?;
            let is_clear = true;
            Ok(Some(Heard { segments, is_clear }))
        };
        while transcript.step(&mut read).unwrap() != Step::Finished {}
        let record = transcript.into_record();
        assert!(record.missing().unwrap().is_empty());
        let segments = record.segments().unwrap();
        let of = |track| segments.iter().filter(move |one| one.track == track);
        let text = |track| of(track).map(|one| one.text.as_str()).collect::<Vec<_>>();
        assert_eq!(words(&text(Track::System).join(" ")), words(EXPECTED));
        for one in of(Track::Microphone) {
            println!("{:?} to {:?}: {}", one.start, one.end, one.text);
        }
        assert_is_story(&text(Track::Microphone).join(" "));
        if knows_times(&model) {
            // A line for each sentence, and not for each window. Parakeet makes one of two of them if the
            // voice does not go down.
            assert!(of(Track::Microphone).count() >= 10);
            let long = Duration::from_secs(12);
            assert!(segments.iter().all(|one| one.end - one.start < long));
        }
    }
}

#[test]
#[ignore = "needs the models"]
fn goes_on_after_a_stop_and_after_macos_ends_the_helper() {
    let (meeting, story) = (meeting(), story());
    let window = &story.samples()[..15 * Clip::RATE as usize];
    for model in models() {
        println!("{}", model.display());
        let mut speech = load(&model).unwrap();
        let start = Instant::now();
        let stop = || start.elapsed() > Duration::from_millis(30);
        let read = speech.read(window, Reading::Everything, &stop);
        println!("stopped after {:?}", start.elapsed());
        assert_eq!(read.unwrap_err().to_string(), "stopped");
        assert!(start.elapsed() < Duration::from_secs(1));
        assert_eq!(speech.transcribe(&meeting).unwrap(), EXPECTED.trim_end());

        let me = std::process::id().to_string();
        let killed = Command::new("/usr/bin/pkill")
            .args(["-9", "-P", &me, "-x", "rym-speech-model"])
            .status();
        assert!(killed.unwrap().success());
        let start = Instant::now();
        assert_eq!(speech.transcribe(&meeting).unwrap(), EXPECTED.trim_end());
        println!("loaded and read again after {:?}", start.elapsed());
    }
}

#[test]
#[ignore = "needs the models"]
fn a_damaged_model_is_an_error() {
    for model in models() {
        println!("{}", model.display());
        let copy = Temporary::path("damaged.gguf");
        // A clone takes no space.
        let cloned = Command::new("/bin/cp")
            .arg("-c")
            .arg(&model)
            .arg(&copy.0)
            .status();
        assert!(cloned.unwrap().success());
        let mut file = File::options()
            .read(true)
            .write(true)
            .open(&copy.0)
            .unwrap();

        // A header that is whole, but has another name for something that the runtime needs.
        let mut header = vec![0; 1 << 20];
        file.read_exact(&mut header).unwrap();
        let key = b"tokenizer.ggml.tokens";
        let at = header.windows(key.len()).position(|bytes| bytes == key);
        file.seek(SeekFrom::Start(at.unwrap() as u64)).unwrap();
        file.write_all(b"tokenizer.ggml.nothin").unwrap();
        speech::check(&copy.0).unwrap();
        let problem = load(&copy.0).err().unwrap();
        assert_eq!(
            problem.root_cause().to_string(),
            "the file is damaged or not supported"
        );

        let size = file.metadata().unwrap().len();
        for size in [size - 1, size / 2] {
            file.set_len(size).unwrap();
            assert!(self::problem(&copy.0).contains("incomplete, damaged"));
        }
    }
}
