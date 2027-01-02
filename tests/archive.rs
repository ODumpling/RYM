//! A meeting on the disk: what it holds, and what is left of it when the process ends at any moment.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::ops::Range;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use rym::archive::{
    Archive, Content, Ended, Gap, Heard, MeetingId, Read, Record, Recorder, SegmentId, State, Step,
    Transcript,
};
use rym::live;
use rym::meeting::{Buffer, Event, HostTime, Track, Why};

const TRACKS: [Track; 2] = [Track::Microphone, Track::System];
const START: HostTime = HostTime(5_000_000_000);

/// The made-up speech has a word every half a second, and each has its own number as its loudness.
/// So the samples alone say which words they have, and a word that comes twice is noticed.
const SLOT: usize = 8000;
const WORD: usize = 3200;
const BUFFER: usize = 1600;

fn sample(track: Track, index: usize) -> f32 {
    let word = index / SLOT;
    let sign = if index.is_multiple_of(2) { 1.0 } else { -1.0 };
    let pause = matches!(word % 31, 6 | 13 | 20);
    let first = if track == Track::Microphone { 0 } else { 3000 };
    match index % SLOT < WORD && !pause {
        true => sign * (0.1 + (first + word) as f32 * 1e-4),
        false => sign * 0.001,
    }
}

/// The numbers of the words, and where they are.
fn words(samples: &[f32]) -> Vec<(usize, Range<usize>)> {
    let mut words = Vec::new();
    let mut end = 0;
    for part in samples.chunk_by(|a, b| (a.abs() > 0.05) == (b.abs() > 0.05)) {
        let start = end;
        end += part.len();
        if part[0].abs() > 0.05 {
            words.push((((part[0].abs() - 0.1) * 1e4).round() as usize, start..end));
        }
    }
    words
}

/// Stands in for Whisper.
fn read(samples: &[f32]) -> Result<Option<Heard>> {
    let segment = |(number, place): (usize, Range<usize>)| live::Segment {
        start: seconds(place.start),
        end: seconds(place.end),
        text: format!("word{number}"),
    };
    Ok(Some(Heard {
        segments: words(samples).into_iter().map(segment).collect(),
        // As if somebody moved away.
        is_clear: words(samples).iter().all(|(number, _)| *number < 20),
    }))
}

fn seconds(samples: usize) -> Duration {
    Duration::from_secs_f64(samples as f64 / 16_000.0)
}

fn audio(track: Track, first: usize, at: Duration) -> Event {
    let samples = (first..first + BUFFER).map(|index| sample(track, index));
    Event::Audio(Buffer {
        track,
        at: START + at,
        samples: samples.collect(),
    })
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("rym-archive-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Self(dir)
    }

    fn archive(&self) -> Archive {
        Archive::new(self.0.join("meetings"))
    }

    fn files(&self) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let mut folders = vec![self.0.clone()];
        while let Some(folder) = folders.pop() {
            for file in fs::read_dir(folder).into_iter().flatten() {
                let path = file.unwrap().path();
                if path.is_dir() {
                    folders.push(path.clone());
                }
                files.push(path);
            }
        }
        files
    }

    fn holds(&self, text: &str) -> bool {
        let files = self.files();
        let mut files = files.iter().filter_map(|path| fs::read(path).ok());
        files.any(|file| {
            file.windows(text.len())
                .any(|bytes| bytes == text.as_bytes())
        })
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Records this many buffers of both tracks.
fn record(recorder: &mut Recorder, buffers: Range<usize>, later: Duration) {
    for buffer in buffers {
        for track in TRACKS {
            let first = buffer * BUFFER;
            let event = audio(track, first, seconds(first) + later);
            recorder.on(&event).unwrap();
        }
    }
}

fn recorded(archive: &Archive, buffers: usize) -> Record {
    let mut recorder = Recorder::new(archive.create().unwrap(), START);
    record(&mut recorder, 0..buffers, Duration::ZERO);
    let end = START + seconds(buffers * BUFFER);
    recorder.end(end, Ended::Stopped).unwrap()
}

fn transcribe(record: Record, read: &mut Read) -> (Record, Step) {
    let mut transcript = Transcript::new(record);
    loop {
        let step = transcript.step(read).unwrap();
        if step != Step::Read {
            return (transcript.into_record(), step);
        }
    }
}

fn sound(record: &Record, track: Track) -> Vec<f32> {
    let mut all = Vec::new();
    while let Some((_, samples)) = record.sound(track, all.len() as u64, 100_000).unwrap() {
        all.extend(samples);
    }
    all
}

/// All words of the audio on the disk are in the transcript, once and in order.
fn check_words(record: &Record) {
    let segments = record.segments().unwrap();
    for track in record.tracks().unwrap() {
        let sound = sound(record, track);
        for (index, heard) in sound.iter().enumerate() {
            let said = sample(track, index);
            assert!((said - heard).abs() < 1e-4, "{track:?} at sample {index}");
        }
        let spoken = words(&sound).into_iter();
        let spoken: Vec<_> = spoken.map(|(number, _)| format!("word{number}")).collect();
        let read = segments.iter().filter(|segment| segment.track == track);
        let read: Vec<_> = read.map(|segment| segment.text.clone()).collect();
        assert_eq!(read, spoken, "{track:?}");
    }
}

fn ids(record: &Record) -> BTreeMap<SegmentId, String> {
    let segments = record.segments().unwrap().into_iter();
    segments.map(|segment| (segment.id, segment.text)).collect()
}

#[test]
fn a_meeting_is_recorded_transcribed_found_and_deleted() {
    let folder = Folder::new("whole");
    let archive = folder.archive();
    assert!(archive.list().unwrap().is_empty());
    let record = recorded(&archive, 300);
    assert_eq!(record.state().unwrap(), State::Processing);
    let (record, step) = transcribe(record, &mut read);
    assert_eq!(step, Step::Finished);
    record.finish(true).unwrap();
    check_words(&record);

    let meeting = &archive.list().unwrap()[0];
    let length = Duration::from_secs(30);
    assert_eq!(
        (meeting.state, meeting.ended),
        (State::Done, Some(Ended::Stopped))
    );
    assert_eq!((meeting.length, meeting.settled), (length, length));
    assert_eq!((meeting.missing, meeting.audio), (0, 2 * 2 * 30 * 16_000));

    let segments = record.segments().unwrap();
    let unclear = |text| {
        segments
            .iter()
            .find(|segment| segment.text == text)
            .unwrap()
            .unclear
    };
    assert!(!unclear("word0") && unclear("word58"));

    // The parts of words are found too, like in the history.
    let found = record.search("WORD12").unwrap();
    let texts: Vec<_> = found.iter().map(|segment| &*segment.text).collect();
    assert_eq!(texts, ["word12"]);
    assert!(found[0].start.abs_diff(Duration::from_secs(6)) < Duration::from_millis(1));

    record.set_note("speakers", &["Somebody"]).unwrap();
    assert_eq!(
        record.note("speakers").unwrap(),
        Some(vec!["Somebody".to_owned()])
    );
    record.set_note("speakers", &["Another"]).unwrap();
    assert!(
        !folder.holds("Somebody"),
        "a replaced note is still in the file"
    );
    assert!(folder.holds("Another") && folder.holds("word12"));

    drop(record);
    archive.delete(meeting.id).unwrap();
    assert!(archive.list().unwrap().is_empty());
    assert_eq!(folder.files(), [folder.0.join("meetings")]);
}

#[test]
fn times_and_gaps_are_those_of_the_meeting() {
    let folder = Folder::new("gaps");
    let mut recorder = Recorder::new(folder.archive().create().unwrap(), START);
    let second = Duration::from_secs(1);
    let off = |track, at: u32, why| Event::Off {
        track,
        at: START + second * at,
        why,
    };
    record(&mut recorder, 0..20, Duration::ZERO);
    let [microphone, system] = TRACKS;
    for event in [
        off(microphone, 2, Why::Muted),
        off(system, 2, Why::Paused),
        off(microphone, 4, Why::Paused),
    ] {
        recorder.on(&event).unwrap();
    }
    record(&mut recorder, 20..40, second * 3);
    let dropped = Event::Dropped {
        track: system,
        from: START + second * 7,
        to: START + second * 8,
    };
    recorder.on(&dropped).unwrap();
    recorder
        .on(&audio(system, 40 * BUFFER, second * 8))
        .unwrap();
    let lost = Why::Lost("Headset was disconnected".into());
    recorder.on(&off(microphone, 7, lost)).unwrap();
    let meeting = recorder.end(START + second * 10, Ended::Stopped).unwrap();

    let parts = |track| -> Vec<_> {
        let parts = meeting.parts(track).unwrap().into_iter();
        let part =
            |part: rym::archive::Part| (part.start.as_millis(), part.end.as_millis(), part.content);
        parts.map(part).collect()
    };
    let lost = Gap::Lost("Headset was disconnected".into());
    assert_eq!(
        parts(microphone),
        [
            (0, 2000, Content::Sound(0)),
            (2000, 4000, Content::Gap(Gap::Muted)),
            (4000, 5000, Content::Gap(Gap::Paused)),
            (5000, 7000, Content::Sound(32_000)),
            (7000, 10_000, Content::Gap(lost)),
        ]
    );
    assert_eq!(
        parts(system),
        [
            (0, 2000, Content::Sound(0)),
            (2000, 5000, Content::Gap(Gap::Paused)),
            (5000, 7000, Content::Sound(32_000)),
            (7000, 8000, Content::Gap(Gap::Dropped)),
            (8000, 8100, Content::Sound(64_000)),
        ]
    );
    // Sound never comes from two parts at once, and a time in a gap leads to the sound after it.
    let (at, samples) = meeting.sound(microphone, 31_000, 5000).unwrap().unwrap();
    assert_eq!((at.as_micros(), samples.len()), (1_937_500, 1000));
    assert_eq!(meeting.sample_at(microphone, second * 3).unwrap(), 32_000);
    assert_eq!(meeting.sample_at(microphone, second * 6).unwrap(), 48_000);
    assert_eq!(meeting.sample_at(microphone, second * 9).unwrap(), 64_000);
    let (meeting, _) = transcribe(meeting, &mut read);
    check_words(&meeting);
}

#[test]
fn times_stay_right_when_the_clocks_drift_apart() {
    let folder = Folder::new("drift");
    let mut recorder = Recorder::new(folder.archive().create().unwrap(), START);
    // This device plays 16000 samples in a second and 200 us, and its times jitter a little.
    let slow = |sample: usize| seconds(sample).mul_f64(1.0002);
    for buffer in 0..3000 {
        let jitter = Duration::from_millis(buffer as u64 % 5);
        let event = audio(
            Track::System,
            buffer * BUFFER,
            slow(buffer * BUFFER) + jitter,
        );
        recorder.on(&event).unwrap();
    }
    let end = START + slow(3000 * BUFFER);
    let (meeting, _) = transcribe(recorder.end(end, Ended::Stopped).unwrap(), &mut read);
    check_words(&meeting);
    for segment in meeting.segments().unwrap() {
        let number: usize = segment.text[4..].parse().unwrap();
        let spoken = slow((number - 3000) * SLOT);
        let error = segment.start.abs_diff(spoken);
        assert!(
            error < Duration::from_millis(20),
            "{} is {error:?} off",
            segment.text
        );
    }
}

#[test]
fn a_transcript_goes_on_at_the_very_sample_where_it_stopped() {
    let folder = Folder::new("sample");
    let mut recorder = Recorder::new(folder.archive().create().unwrap(), START);
    // Without a pause, so a window ends within the speech. The clock jumps between the buffers.
    let voice = |index: usize| 0.3 + (index * 7919 % 1009) as f32 * 1e-4;
    for buffer in 0..900 {
        let first = buffer * BUFFER;
        let jump = Duration::from_millis([0, 40, 5, 45][buffer / 7 % 4]);
        let samples = (first..first + BUFFER).map(voice).collect();
        let (track, at) = (Track::System, START + seconds(first) + jump);
        let buffer = Buffer { track, at, samples };
        recorder.on(&Event::Audio(buffer)).unwrap();
    }
    let end = START + seconds(900 * BUFFER);
    let mut record = recorder.end(end, Ended::Stopped).unwrap();
    let mut heard = Vec::new();
    loop {
        let mut left = 1;
        let mut once = |samples: &[f32]| {
            if left == 0 {
                return Ok(None);
            }
            left -= 1;
            heard.extend_from_slice(samples);
            read(samples)
        };
        let step;
        (record, step) = transcribe(record, &mut once);
        if step == Step::Finished {
            break;
        }
    }
    let sound = sound(&record, Track::System);
    assert_eq!(heard.len(), sound.len());
    assert!(heard == sound);
}

#[test]
fn a_part_that_fails_is_missing_until_it_works() {
    let folder = Folder::new("missing");
    let archive = folder.archive();
    let tries = RefCell::new(Vec::new());
    let mut fails = |samples: &[f32]| {
        if words(samples).iter().any(|(number, _)| *number == 25) {
            tries.borrow_mut().push(samples.to_vec());
            bail!("the model failed");
        }
        read(samples)
    };
    let (record, step) = transcribe(recorded(&archive, 600), &mut fails);
    assert_eq!((step, tries.borrow().len()), (Step::Finished, 2));
    let missing = &record.missing().unwrap()[..];
    let [part] = missing else {
        panic!("{missing:?}")
    };
    assert_eq!(
        (part.track, &*part.why),
        (Track::Microphone, "the model failed")
    );
    let lost = Duration::from_millis(12_500);
    assert!(part.start <= lost && lost < part.end, "{part:?}");

    // The audio is the only copy of that part, so it stays, whatever the user prefers.
    record.finish(false).unwrap();
    assert_eq!(record.state().unwrap(), State::Done);
    assert!(record.meeting().unwrap().audio > 0);
    let before = ids(&record);
    assert!(!before.values().any(|text| text == "word25"));

    record.resume().unwrap();
    let transcript = Transcript::new(record);
    transcript.retry(&mut fails).unwrap();
    assert_eq!(transcript.record().missing().unwrap().len(), 1);
    // The same window each time, whatever is around it.
    assert_eq!(tries.borrow().len(), 4);
    assert!(
        tries
            .borrow()
            .iter()
            .all(|tried| tried == &tries.borrow()[0])
    );
    transcript.retry(&mut |_| Ok(None)).unwrap();
    assert_eq!(ids(transcript.record()), before);
    transcript.retry(&mut read).unwrap();
    transcript.retry(&mut read).unwrap();
    let record = transcript.record();
    assert!(record.missing().unwrap().is_empty());
    check_words(record);
    let after = ids(record);
    assert!(before.iter().all(|(id, text)| after.get(id) == Some(text)));

    record.finish(false).unwrap();
    assert_eq!(record.meeting().unwrap().audio, 0);
    assert_eq!(ids(record), after);
    assert_eq!(
        record.parts(Track::System).unwrap()[0].end,
        Duration::from_secs(60)
    );
}

#[test]
fn a_transcript_that_stops_goes_on_without_reading_twice() {
    let folder = Folder::new("stops");
    let archive = folder.archive();
    let mut record = recorded(&archive, 900);
    for stop in 0.. {
        let mut left = stop % 3;
        let mut stops = |samples: &[f32]| {
            if left == 0 {
                return Ok(None);
            }
            left -= 1;
            read(samples)
        };
        let before = ids(&record);
        let (next, step) = transcribe(record, &mut stops);
        record = next;
        let after = ids(&record);
        assert!(before.iter().all(|(id, text)| after.get(id) == Some(text)));
        if step == Step::Finished {
            break;
        }
        assert!(stop < 200, "it does not get on");
    }
    check_words(&record);
}

#[test]
fn what_cannot_be_read_is_shown_and_can_be_deleted() {
    let folder = Folder::new("damaged");
    let archive = folder.archive();
    let id = recorded(&archive, 10).id();
    let path = folder.0.join(format!("meetings/{}", id.0));
    fs::write(
        path.join("meeting.sqlite3"),
        "not a database, but long enough to be one".repeat(9),
    )
    .unwrap();
    for rest in ["12.new", "13.deleted"] {
        fs::create_dir(folder.0.join("meetings").join(rest)).unwrap();
        fs::write(
            folder.0.join("meetings").join(rest).join("microphone.pcm"),
            "x",
        )
        .unwrap();
    }
    assert!(archive.recover().unwrap().is_empty());
    let meetings = archive.list().unwrap();
    assert_eq!(meetings.len(), 1);
    assert_eq!(meetings[0].state, State::Failed);
    assert!(meetings[0].problem.is_some());
    // Nor does it hide the others from a search.
    let (record, _) = transcribe(recorded(&archive, 10), &mut read);
    let words = record.id();
    let half = recorded(&archive, 10).id();
    let half = folder
        .0
        .join(format!("meetings/{}/meeting.sqlite3", half.0));
    rusqlite::Connection::open(half)
        .unwrap()
        .execute_batch("DROP TABLE words")
        .unwrap();
    let found = rym::review::search(&archive, "word0").unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].meeting, words);
    for meeting in archive.list().unwrap() {
        archive.delete(meeting.id).unwrap();
    }
    archive.delete(id).unwrap();
    archive.delete(id).unwrap();
    assert_eq!(folder.files(), [folder.0.join("meetings")]);
}

/// What the process does that `kill` ends: a meeting of 100 s, as fast as the disk takes it, or the
/// rest of one that was interrupted.
#[test]
#[ignore = "runs in a process of its own"]
fn child() {
    let archive = Archive::new(std::env::var_os("RYM_TEST_ARCHIVE").unwrap().into());
    let id = match std::env::var("RYM_TEST_MEETING") {
        Ok(id) => MeetingId(id.parse().unwrap()),
        Err(_) => {
            let new = archive.create().unwrap();
            let id = new.id();
            thread::spawn(move || {
                let mut recorder = Recorder::new(new, START);
                for part in 0..10u32 {
                    let later = Duration::from_secs(2) * part;
                    let first = part as usize * 100;
                    record(&mut recorder, first..first + 100, later);
                    for track in TRACKS {
                        let at = START + seconds((first + 100) * BUFFER) + later;
                        let why = Why::Paused;
                        recorder.on(&Event::Off { track, at, why }).unwrap();
                    }
                }
                let end = START + seconds(1000 * BUFFER) + Duration::from_secs(20);
                recorder.end(end, Ended::Stopped).unwrap();
            });
            id
        }
    };
    let mut transcript = Transcript::new(archive.open(id).unwrap());
    while transcript.step(&mut read).unwrap() != Step::Finished {}
    transcript.record().finish(true).unwrap();
}

#[test]
fn nothing_is_lost_or_twice_when_the_process_is_killed_at_any_moment() {
    let kills = std::env::var("RYM_KILLS").map_or(25, |kills| kills.parse().unwrap());
    let folder = Folder::new("kill");
    let archive = folder.archive();
    let run = |meeting: Option<MeetingId>| {
        let mut child = Command::new(std::env::current_exe().unwrap());
        child.args(["child", "--exact", "--ignored", "--quiet"]);
        child.env("RYM_TEST_ARCHIVE", archive.dir());
        child.stdout(Stdio::null());
        if let Some(id) = meeting {
            child.env("RYM_TEST_MEETING", id.0.to_string());
        }
        child.spawn().unwrap()
    };
    // How long it takes if nobody ends it. The kills are spread over that, but one that comes too late
    // does not count.
    let started = Instant::now();
    assert!(run(None).wait().unwrap().success());
    let mut whole = started.elapsed();
    let id = archive.list().unwrap()[0].id;
    check_words(&archive.open(id).unwrap());
    archive.delete(id).unwrap();

    let mut random = 0x2545_f491_4f6c_dd1d ^ u64::from(std::process::id());
    let mut moment = move || {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random >> 11) as f64 / (1u64 << 53) as f64
    };
    let mut ended_in = BTreeMap::new();
    let mut killed = 0;
    while killed < kills {
        let mut meeting = None;
        loop {
            let mut child = run(meeting);
            // More of them early, when the files are new.
            thread::sleep(whole.mul_f64(moment().powi(2)));
            child.kill().unwrap();
            child.wait().unwrap();
            let state = archive.list().unwrap().first().map(|meeting| meeting.state);
            if state == Some(State::Done) {
                whole = whole.mul_f64(0.9);
            } else {
                killed += 1;
                *ended_in.entry(format!("{state:?}")).or_insert(0) += 1;
            }
            let interrupted = archive.recover().unwrap();
            let Some(found) = archive.list().unwrap().pop() else {
                // Killed before the first sound.
                assert!(interrupted.is_empty() && folder.files().len() <= 1);
                break;
            };
            if found.state != State::Done {
                assert_eq!(
                    (interrupted, found.state),
                    (vec![found.id], State::Interrupted)
                );
            }
            let record = archive.open(found.id).unwrap();
            let before = ids(&record);
            // Half of the time, the next process is killed as well.
            if found.state != State::Done && moment() < 0.5 && killed < kills {
                record.resume().unwrap();
                meeting = Some(found.id);
                continue;
            }
            record.resume().unwrap();
            let (record, step) = transcribe(record, &mut read);
            assert_eq!(step, Step::Finished);
            let after = ids(&record);
            assert!(before.iter().all(|(id, text)| after.get(id) == Some(text)));
            check_words(&record);
            record.finish(false).unwrap();
            drop(record);
            archive.delete(found.id).unwrap();
            assert_eq!(folder.files(), [folder.0.join("meetings")]);
            break;
        }
    }
    println!("{killed} kills within {whole:.1?}, by the state they left: {ended_in:?}");
}

/// Makes the disk with a tool of macOS.
#[cfg(target_os = "macos")]
mod on_a_small_disk {
    use std::fs::File;
    use std::io::Write;

    use rym::archive::Room;

    use super::*;

    /// Runs a tool of macOS.
    fn run(tool: &str, args: &[&str]) {
        let ran = Command::new(tool).args(args).output().unwrap();
        assert!(ran.status.success(), "{tool} {args:?}: {ran:?}");
    }

    /// A disk image at this path.
    struct Attached(String);

    impl Drop for Attached {
        fn drop(&mut self) {
            run("hdiutil", &["detach", "-force", &self.0]);
        }
    }

    #[test]
    fn a_full_disk_keeps_what_was_saved() {
        let folder = Folder::new("disk");
        fs::create_dir_all(&folder.0).unwrap();
        let path = |name: &str| folder.0.join(name).to_str().unwrap().to_owned();
        let (image, disk) = (path("disk.dmg"), path("disk"));
        run(
            "hdiutil",
            &[
                "create", "-size", "24m", "-fs", "HFS+", "-volname", "rym", &image,
            ],
        );
        run(
            "hdiutil",
            &["attach", "-nobrowse", "-mountpoint", &disk, &image],
        );
        let _attached = Attached(disk.clone());
        let archive = Archive::new(PathBuf::from(&disk).join("meetings"));
        assert_eq!(archive.room().unwrap(), Room::Full);

        let other = PathBuf::from(&disk).join("other");
        let mut recorder = Recorder::new(archive.create().unwrap(), START);
        record(&mut recorder, 0..600, Duration::ZERO);
        let mut filler = File::create(&other).unwrap();
        while filler.write_all(&[1; 16_384]).is_ok() {}
        let mut buffers = 600..100_000;
        let error = buffers.find_map(|buffer| {
            let first = buffer * BUFFER;
            let mut both = TRACKS.iter();
            both.find_map(|track| recorder.on(&audio(*track, first, seconds(first))).err())
        });
        assert!(error.is_some(), "the disk did not get full");
        // Whether the end can still be saved or not, nothing before it is lost.
        let ended = recorder.end(START + seconds(buffers.start * BUFFER), Ended::Disk);
        println!("the end on a full disk: {:?}", ended.map(|_| "saved"));
        assert_eq!(archive.list().unwrap().len(), 1);
        let _ = archive.recover();

        assert!(filler.metadata().unwrap().len() > 10_000_000);
        drop(filler);
        fs::remove_file(other).unwrap();
        archive.recover().unwrap();
        let meeting = archive.list().unwrap().remove(0);
        assert!(meeting.length >= Duration::from_secs(60), "{meeting:?}");
        let record = archive.open(meeting.id).unwrap();
        record.resume().unwrap();
        let (record, step) = transcribe(record, &mut read);
        assert_eq!(step, Step::Finished);
        check_words(&record);
        drop(record);
        archive.delete(meeting.id).unwrap();
    }
}
