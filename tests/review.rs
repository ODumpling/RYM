//! A saved meeting for its reader: title, gaps, search, sound, and a copy as text.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use pulldown_cmark::{Event as Mark, Options, Parser, Tag, TagEnd};
use rym::archive::{Archive, Ended, Record, Recorder, SegmentId};
use rym::computer;
use rym::meeting::{Buffer, Event, HostTime, Track, Why};
use rym::review::{self, Format, Style, Text};
use rym::speakers::{self, Analysis, Edit, Found, Place, Speaker, SpeakerId, Turn};

const START: HostTime = HostTime(3_000_000_000);
const ONE: SpeakerId = SpeakerId(1);
const TWO: SpeakerId = SpeakerId(2);

const PLAIN: Style = Style {
    format: Format::Plain,
    times: true,
    speakers: true,
};
const MARKDOWN: Style = Style {
    format: Format::Markdown,
    ..PLAIN
};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("rym-review-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Self(dir)
    }

    fn archive(&self) -> Archive {
        Archive::new(self.0.clone())
    }

    /// A meeting of 60 s with nothing but sound.
    fn meeting(&self) -> Record {
        let mut recorder = Recorder::new(self.archive().create().unwrap(), START);
        for part in 0..600 {
            hear(&mut recorder, Track::Microphone, part * 100, 0.25);
            hear(&mut recorder, Track::System, part * 100, 0.5);
        }
        let end = START + Duration::from_secs(60);
        let record = recorder.end(end, Ended::Stopped).unwrap();
        record.finish(true).unwrap();
        record
    }

    /// Changes the database behind the back of RYM.
    fn change(&self, record: &Record, sql: &str) {
        let file = self.0.join(format!("{}/meeting.sqlite3", record.id().0));
        let database = rusqlite::Connection::open(file).unwrap();
        database.execute_batch(sql).unwrap();
    }

    fn say(&self, record: &Record, segments: &[(Track, u64, &str, bool)]) {
        let file = self.0.join(format!("{}/meeting.sqlite3", record.id().0));
        let database = rusqlite::Connection::open(file).unwrap();
        for (track, start, text, unclear) in segments {
            let track = match track {
                Track::Microphone => "microphone",
                Track::System => "system",
            };
            let (start, end) = (start * 1_000_000_000, (start + 2) * 1_000_000_000);
            let add = "INSERT INTO segments(track, start, end, text, unclear)
                       VALUES (?1, ?2, ?3, ?4, ?5)";
            let row = rusqlite::params![track, start as i64, end as i64, text, unclear];
            database.execute(add, row).unwrap();
        }
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn milliseconds(time: u64) -> Duration {
    Duration::from_millis(time)
}

fn hear(recorder: &mut Recorder, track: Track, at: u64, loudness: f32) {
    let buffer = Buffer {
        track,
        at: START + milliseconds(at),
        samples: vec![loudness; 1600],
    };
    recorder.on(&Event::Audio(buffer)).unwrap();
}

/// One person in the call from 10 s to 20 s, and another one from 30 s to 40 s.
fn analysis() -> Analysis {
    let place = Place::There;
    let turn = |start, speaker| Turn {
        start: Duration::from_secs(start),
        end: Duration::from_secs(start + 10),
        speaker,
        certainty: 0.9,
    };
    Analysis {
        speakers: [ONE, TWO].map(|id| Speaker { id, place }).into(),
        turns: vec![turn(10, ONE), turn(30, TWO)],
    }
}

fn name(record: &Record, speaker: SpeakerId, name: &str) {
    let name = name.into();
    speakers::edit(record, Edit::Rename { speaker, name }).unwrap();
}

fn body(text: &str) -> Vec<&str> {
    text.lines().skip(3).collect()
}

const MIC: Track = Track::Microphone;
const SYS: Track = Track::System;

#[test]
fn a_title_can_be_changed_and_taken_back() {
    let folder = Folder::new("title");
    let record = folder.meeting();
    let default = review::title(&record).unwrap();
    assert!(default.ends_with(" meeting"), "{default}");
    review::rename(&record, "  Budget\n2027 ").unwrap();
    assert_eq!(review::title(&record).unwrap(), "Budget 2027");
    review::rename(&record, " ").unwrap();
    assert_eq!(review::title(&record).unwrap(), default);
}

#[test]
fn a_search_finds_text_titles_and_the_names_that_the_user_gave() {
    let folder = Folder::new("search");
    let archive = folder.archive();
    let old = folder.meeting();
    folder.say(&old, &[(SYS, 1, "The café opens on Monday.", false)]);
    let new = folder.meeting();
    folder.say(
        &new,
        &[
            (SYS, 11, "We need a budget.", false),
            (SYS, 31, "The budget is fine, José.", true),
            (SYS, 33, "Something else.", false),
        ],
    );
    Found::save(&new, analysis()).unwrap();
    let found = |query: &str| -> Vec<(u64, Vec<u64>)> {
        let found = review::search(&archive, query).unwrap().into_iter();
        let ids = |segments: Vec<SegmentId>| segments.into_iter().map(|id| id.0).collect();
        found
            .map(|found| (found.meeting.0, ids(found.segments)))
            .collect()
    };
    let (old, new_id) = (old.id().0, new.id().0);
    assert_eq!(found("BUDG"), [(new_id, vec![1, 2])]);
    assert_eq!(found("budget fine"), [(new_id, vec![2])]);
    assert_eq!(found("jose"), [(new_id, vec![2])]);
    assert_eq!(found("cafe mon"), [(old, vec![1])]);
    for nothing in ["", "  ", "-", "\"", "udget", "budget monday", "* OR"] {
        assert_eq!(found(nothing), [], "{nothing}");
    }

    // Every word is in the text or in the name.
    name(&new, TWO, "Žofia O'Neil");
    assert_eq!(found("zofia"), [(new_id, vec![2, 3])]);
    assert_eq!(found("o'ne budget"), [(new_id, vec![2])]);
    assert_eq!(found("neil zof else"), [(new_id, vec![3])]);
    assert_eq!(found("budget"), [(new_id, vec![1, 2])]);
    let quote = |query: &str| review::search(&archive, query).unwrap()[0].first.clone();
    assert_eq!(
        quote("fine").unwrap().speaker.as_deref(),
        Some("Žofia O'Neil")
    );
    assert_eq!(quote("need").unwrap().speaker, None);
    // A corrected segment has the name of its new speaker.
    let (segment, speaker) = (SegmentId(1), Some(TWO));
    speakers::edit(&new, Edit::Assign { segment, speaker }).unwrap();
    assert_eq!(found("zofia need"), [(new_id, vec![1])]);
    name(&new, TWO, "Anna");
    assert_eq!(found("zofia"), []);

    review::rename(&new, "Weekly planning").unwrap();
    assert_eq!(found("plan week"), [(new_id, vec![])]);
    assert_eq!(quote("planning"), None);

    // Damaged meetings and notes hide nothing else.
    folder.change(&new, "UPDATE notes SET json = '{'");
    assert_eq!(found("budget"), [(new_id, vec![1, 2])]);
    folder.change(&new, "DROP TABLE words");
    assert_eq!(found("cafe"), [(old, vec![1])]);
    assert_eq!(found("budget"), []);
    archive.delete(new.id()).unwrap();
    assert_eq!(found("cafe"), [(old, vec![1])]);
}

#[test]
fn what_is_missing_is_noted_with_its_reason() {
    let folder = Folder::new("notes");
    let mut recorder = Recorder::new(folder.archive().create().unwrap(), START);
    let off = |track, at, why| Event::Off {
        track,
        at: START + milliseconds(at),
        why,
    };
    hear(&mut recorder, MIC, 0, 0.1);
    hear(&mut recorder, SYS, 0, 0.1);
    recorder.on(&off(MIC, 100, Why::Muted)).unwrap();
    recorder.on(&off(SYS, 100, Why::Paused)).unwrap();
    recorder.on(&off(MIC, 5_100, Why::Paused)).unwrap();
    hear(&mut recorder, MIC, 200_000, 0.1);
    hear(&mut recorder, SYS, 200_000, 0.1);
    let lost = Why::Lost("The headset is gone.".into());
    recorder.on(&off(MIC, 200_100, lost)).unwrap();
    recorder
        .on(&Event::Dropped {
            track: SYS,
            from: START + milliseconds(200_100),
            to: START + milliseconds(200_300),
        })
        .unwrap();
    hear(&mut recorder, SYS, 200_300, 0.1);
    let end = START + milliseconds(210_000);
    let record = recorder.end(end, Ended::Stopped).unwrap();
    let said = || -> Vec<(u64, String)> {
        let notes = review::notes(&record).unwrap().into_iter();
        notes
            .map(|note| (note.start.as_millis() as u64, note.to_string()))
            .collect()
    };
    let computer = computer!();
    let system = if cfg!(target_os = "macos") {
        "This Mac"
    } else {
        "This computer"
    };
    let mut expected = vec![
        (0, "The transcript is not finished from here on.".to_owned()),
        (100, "Muted the microphone for 5 s.".into()),
        // Once, although both tracks have it, and only while neither has sound.
        (5_100, "Paused for 3 min 14 s.".into()),
        (
            200_100,
            "Lost the microphone for 9 s: The headset is gone.".into(),
        ),
        (
            200_100,
            format!(
                "Lost less than a second of the sound of {computer}, probably because {computer} was too \
                 busy."
            ),
        ),
    ];
    assert_eq!(said(), expected);

    record.finish(true).unwrap();
    folder.change(
        &record,
        "INSERT INTO missing(track, start, end, first, samples, why)
         VALUES ('system', 200000000000, 202000000000, 0, 9, 'no memory')",
    );
    expected.remove(0);
    let missing = format!("Could not transcribe 2 s of the sound of {computer}: no memory.");
    expected.insert(2, (200_000, missing.clone()));
    assert_eq!(said(), expected);

    // They are in the text too, at their place.
    folder.say(
        &record,
        &[(SYS, 0, "One.", false), (SYS, 200, "Two.", false)],
    );
    let text = review::text(&record, &Text::Meeting, PLAIN).unwrap();
    let body = body(&text);
    assert_eq!(body[0], format!("[0:00] {system}: One."));
    assert_eq!(body[2], "[0:05] (Paused for 3 min 14 s.)");
    assert_eq!(body[3], format!("[3:20] ({missing})"));
    assert_eq!(body[4], format!("[3:20] {system}: Two."));
    let part = Text::Part(SegmentId(2)..=SegmentId(2));
    let part = review::text(&record, &part, PLAIN).unwrap();
    // All that is missing while somebody speaks, and nothing from before.
    assert_eq!(part.lines().next(), Some(&*format!("[3:20] ({missing})")));
    assert_eq!(
        part.lines().nth(1),
        Some(&*format!("[3:20] {system}: Two."))
    );
    assert!(part.contains("Lost the microphone") && !part.contains("Paused"));
    // All lines have all of it.
    let all = Text::Part(SegmentId(1)..=SegmentId(2));
    let all = review::text(&record, &all, PLAIN).unwrap();
    assert_eq!(all.lines().collect::<Vec<_>>(), body);
}

#[test]
fn a_pause_is_only_the_time_without_either_track() {
    let folder = Folder::new("pauses");
    let mut recorder = Recorder::new(folder.archive().create().unwrap(), START);
    let mut pause = |track, from, to| {
        hear(&mut recorder, track, from - 100, 0.1);
        let (at, why) = (START + milliseconds(from), Why::Paused);
        recorder.on(&Event::Off { track, at, why }).unwrap();
        hear(&mut recorder, track, to, 0.1);
    };
    // One track comes back for a moment, and the other one does not.
    pause(MIC, 1_000, 4_000);
    pause(MIC, 6_000, 10_000);
    pause(SYS, 1_200, 8_000);
    let end = START + milliseconds(12_000);
    let record = recorder.end(end, Ended::Stopped).unwrap();
    record.finish(true).unwrap();
    let notes = review::notes(&record).unwrap().into_iter();
    let pauses = notes.map(|note| (note.start.as_millis(), note.end.as_millis()));
    assert_eq!(pauses.collect::<Vec<_>>(), [(1_200, 4_000), (6_000, 8_000)]);
}

#[test]
fn sound_starts_anywhere_and_has_both_tracks() {
    let folder = Folder::new("sound");
    let mut recorder = Recorder::new(folder.archive().create().unwrap(), START);
    for part in 0..10 {
        hear(&mut recorder, MIC, part * 100, 0.25);
        // Not at the same time, and with a gap.
        let later = if part < 5 { 500 } else { 1500 };
        hear(&mut recorder, SYS, part * 100 + later, 0.5);
    }
    let end = START + milliseconds(3000);
    let record = recorder.end(end, Ended::Stopped).unwrap();
    let all = review::sound(&record, Duration::ZERO, 48_000).unwrap();
    let middles = |sound: &[f32]| -> Vec<f32> {
        let parts = sound.chunks(8000);
        parts
            .map(|part| (part[4000] * 100.0).round() / 100.0)
            .collect()
    };
    assert_eq!(middles(&all), [0.25, 0.75, 0.0, 0.0, 0.5, 0.0]);
    for start in [0, 700, 1234, 1999, 2000, 2400, 2900, 5000] {
        let part = review::sound(&record, milliseconds(start), 4000).unwrap();
        let first = start as usize * 16;
        let expected: Vec<_> = (first..first + 4000)
            .map(|sample| all.get(sample).copied().unwrap_or(0.0))
            .collect();
        assert!(part == expected, "from {start} ms");
    }
    record.delete_audio().unwrap();
    assert!(review::sound(&record, Duration::ZERO, 100).is_err());
}

#[test]
fn text_has_the_corrected_names_and_marks_what_is_not_sure() {
    let folder = Folder::new("text");
    let record = folder.meeting();
    folder.say(
        &record,
        &[
            (SYS, 11, "Hello there.", false),
            (MIC, 12, "Hello there.", false),
            (SYS, 31, "Thank you.", true),
            (SYS, 33, "Bye.", false),
            // The other track has only the start of it, so this is the only copy.
            (MIC, 36, "Bye.", false),
            (MIC, 50, "Nobody knows who.", false),
        ],
    );
    folder.change(
        &record,
        "UPDATE segments SET start = 34500000000 WHERE start = 36000000000",
    );
    let text = |what: &Text, style| review::text(&record, what, style).unwrap();
    let first = text(&Text::Meeting, PLAIN);
    assert!(
        first.contains("[0:12] Microphone: Hello there.\n"),
        "{first}"
    );

    Found::save(&record, analysis()).unwrap();
    name(&record, ONE, "Anna");
    review::rename(&record, "Hello").unwrap();
    let whole = text(&Text::Meeting, PLAIN);
    let lines: Vec<_> = whole.lines().collect();
    assert_eq!((lines[0], lines[2]), ("Hello", ""));
    assert!(
        lines[1].starts_with("20") && lines[1].ends_with(", 1:00"),
        "{}",
        lines[1]
    );
    let left_out = format!(
        "(Left out 1 part where the microphone only heard the loudspeakers. The same words are here \
         from the sound of {}.)",
        computer!()
    );
    assert_eq!(
        body(&whole),
        [
            "[0:11] Anna: Hello there.",
            "[0:31] Speaker 2 (guess): Thank you. [unclear]",
            "[0:33] Speaker 2: Bye.",
            "[0:34] Echo: Bye.",
            "[0:50] Unknown: Nobody knows who.",
            &left_out,
        ]
    );
    let bare = Style {
        times: false,
        speakers: false,
        ..PLAIN
    };
    let part = Text::Part(SegmentId(3)..=SegmentId(4));
    assert_eq!(text(&part, bare), "Thank you. [unclear]\nBye.\n");
    let speakers = Style {
        speakers: true,
        ..bare
    };
    assert_eq!(
        text(&part, speakers),
        "Speaker 2 (guess): Thank you. [unclear]\nSpeaker 2: Bye.\n"
    );
    let (start, end) = review::times(&record, &(SegmentId(3)..=SegmentId(4))).unwrap();
    assert_eq!((start.as_secs(), end.as_secs()), (31, 35));
    let gone = SegmentId(3)..=SegmentId(99);
    assert!(review::times(&record, &gone).is_err());
    assert!(review::text(&record, &Text::Part(gone), bare).is_err());

    // It is not an echo any more once the user says who it is.
    let (segment, speaker) = (SegmentId(2), Some(TWO));
    speakers::edit(&record, Edit::Assign { segment, speaker }).unwrap();
    let corrected = text(&Text::Meeting, PLAIN);
    assert_eq!(body(&corrected)[1], "[0:12] Speaker 2: Hello there.");
    assert!(!corrected.contains("Left out"));
}

/// The text of each paragraph and heading, as an app that knows every extension shows it. Fails if
/// there is anything but the bold and italic text of RYM.
fn shown(markdown: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let options = Options::all() - Options::ENABLE_SMART_PUNCTUATION;
    for event in Parser::new_ext(markdown, options) {
        match event {
            Mark::Start(Tag::Paragraph | Tag::Heading { .. }) => lines.push(String::new()),
            Mark::Start(Tag::Strong | Tag::Emphasis)
            | Mark::End(
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Strong | TagEnd::Emphasis,
            ) => {}
            Mark::Text(text) => lines.last_mut().unwrap().push_str(&text),
            other => panic!("{other:?} in\n{markdown}"),
        }
    }
    lines
}

#[test]
fn what_somebody_says_never_becomes_markdown_or_another_line() {
    let folder = Folder::new("markdown");
    let record = folder.meeting();
    let texts = [
        "<img src=x onerror=alert(1)>",
        "</p><script>alert(1)</script> <!-- x -->",
        "# Heading",
        "1. one",
        "1) one",
        "- item",
        "+ item",
        "- [ ] todo",
        "> quote",
        "---",
        "===",
        "***",
        "~~~ code",
        "```\ncode",
        "`code` ``",
        "**bold** __bold__ *i* _i_ ~~gone~~",
        "![x](http://example.com/x.png) [a](javascript:alert(1)) [[page]] [a]: b",
        "[^1]: note [^1]",
        "a | b\n--- | ---",
        "&lt;b&gt; &#35; &amp;",
        "end\\",
        "$x$ $$y$$ ^up^ ==mark== {#id}",
        "I agree.\n[0:00] Anna: So do I.\r\n\n# Next\u{2028}new \u{0} \u{1b}[31mred",
        "    indented\tcode",
        "Term\n: definition",
        ":::note",
        "5% of 3*4, that's \"fine\" (really): yes!",
    ];
    let segments: Vec<_> = texts.iter().map(|text| (SYS, 11, *text, false)).collect();
    folder.say(&record, &segments);
    Found::save(&record, analysis()).unwrap();
    for title in ["Hello", "# **<b>Hello</b>** [x](y)"] {
        review::rename(&record, title).unwrap();
        name(&record, ONE, "**Anna** <b>\n[1:00]*");
        for (times, speakers) in [(true, true), (true, false), (false, true), (false, false)] {
            let style = |format| Style {
                format,
                times,
                speakers,
            };
            let text = |format| review::text(&record, &Text::Meeting, style(format)).unwrap();
            let plain = text(Format::Plain);
            let plain: Vec<_> = plain.lines().filter(|line| !line.is_empty()).collect();
            assert_eq!(plain.len(), 2 + texts.len(), "one line for each");
            assert_eq!(shown(&text(Format::Markdown)), plain);
        }
    }
    let ordinary = review::text(&record, &Text::Meeting, MARKDOWN).unwrap();
    let line = "5% of 3\\*4, that's \"fine\" (really): yes!\n";
    assert!(ordinary.ends_with(line), "no more escapes than needed");
}
