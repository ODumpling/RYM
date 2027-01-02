//! The summary of a saved meeting: what the model reads, what the user changes, and the Markdown.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use rym::archive::{Archive, Ended, Record, Recorder, SegmentId, State};
use rym::computer;
use rym::meeting::{Buffer, Event, HostTime, Track};
use rym::speakers::{self, Analysis, Found, Place, Speaker, SpeakerId, Turn};
use rym::summary::kept::{self, By, Choice, Edit, Kept, Kind, Version, Words};
use rym::summary::{Claim, Detail, Summary, Support, Task};

const START: HostTime = HostTime(3_000_000_000);
const ONE: SpeakerId = SpeakerId(1);
const TWO: SpeakerId = SpeakerId(2);

/// A meeting of a minute, in a folder that goes at the end.
struct Meeting(PathBuf, Record);

impl Meeting {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("rym-kept-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut recorder = Recorder::new(Archive::new(dir.clone()).create().unwrap(), START);
        for part in 0..600 {
            for track in [Track::Microphone, Track::System] {
                let at = START + Duration::from_millis(part * 100);
                let samples = vec![0.25; 1600];
                let buffer = Buffer { track, at, samples };
                recorder.on(&Event::Audio(buffer)).unwrap();
            }
        }
        let end = START + Duration::from_secs(60);
        let record = recorder.end(end, Ended::Stopped).unwrap();
        record.finish(true).unwrap();
        let place = Place::There;
        let turn = |start, speaker, certainty| Turn {
            start: Duration::from_secs(start),
            end: Duration::from_secs(start + 10),
            speaker,
            certainty,
        };
        let analysis = Analysis {
            speakers: [ONE, TWO].map(|id| Speaker { id, place }).into(),
            turns: vec![turn(10, ONE, 0.9), turn(30, TWO, 0.9), turn(50, TWO, 0.2)],
        };
        Found::save(&record, analysis).unwrap();
        let meeting = Self(dir, record);
        meeting.say(1, "system", 10, "We take the blue one.", false);
        meeting.say(2, "system", 30, "I'll call Anna on Friday.", false);
        meeting.say(3, "system", 50, "Thank you.", true);
        meeting
    }

    /// Changes the database behind the back of RYM.
    fn change(&self, sql: &str) {
        let file = self.0.join(format!("{}/meeting.sqlite3", self.1.id().0));
        let database = rusqlite::Connection::open(file).unwrap();
        database.execute_batch(sql).unwrap();
    }

    fn say(&self, id: u64, track: &str, start: u64, text: &str, unclear: bool) {
        let text = text.replace('\'', "''");
        self.change(&format!(
            "INSERT INTO segments VALUES
             ({id}, '{track}', {start}000000000, {}000000000, '{text}', {unclear})",
            start + 2
        ));
    }

    fn miss(&self, track: &str, start: u64, end: u64) {
        self.change(&format!(
            "INSERT INTO missing(track, start, end, first, samples, why) VALUES
             ('{track}', {start}000000000, {end}000000000, {start}, 1, 'a test')"
        ));
    }

    /// As if the model had written it just now.
    fn write(&self, summary: Summary, now: u64) {
        let transcript = kept::transcript(&self.1).unwrap();
        kept::add(&self.1, &transcript, summary, now).unwrap();
    }

    fn current(&self) -> Version {
        Kept::of(&self.1).unwrap().current.unwrap()
    }

    fn is_outdated(&self) -> bool {
        let transcript = kept::transcript(&self.1).unwrap();
        self.current().is_outdated(&transcript)
    }
}

impl Drop for Meeting {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn claim(text: &str, source: u64, unsupported: &[&str]) -> Claim {
    Claim {
        text: text.into(),
        sources: vec![SegmentId(source)],
        support: Support::Related,
        unsupported: unsupported.iter().map(|&text| text.into()).collect(),
    }
}

fn detail(text: &str, supported: bool) -> Option<Detail> {
    let text = text.into();
    Some(Detail { text, supported })
}

fn summary() -> Summary {
    Summary {
        overview: vec![claim("They chose a color", 1, &[])],
        decisions: vec![claim("Take the blue one from Oslo", 1, &["Oslo"])],
        tasks: vec![Task {
            what: claim("Call Anna", 2, &[]),
            owner: detail("Ben", false),
            due: None,
        }],
        missing: Vec::new(),
    }
}

fn words(text: &str, owner: &str, due: &str) -> Words {
    let [text, owner, due] = [text, owner, due].map(Into::into);
    Words { text, owner, due }
}

fn texts(version: &Version) -> Vec<&str> {
    let shown = version.shown();
    shown.map(|item| item.claim.text.as_str()).collect()
}

#[test]
fn the_model_reads_names_but_no_guess_and_no_echo() {
    let meeting = Meeting::new("reads");
    let name = "Ben".into();
    speakers::edit(&meeting.1, speakers::Edit::Rename { speaker: ONE, name }).unwrap();
    // The microphone hears the loudspeakers. Without an echo on it, this text stays.
    meeting.say(4, "microphone", 31, "I will call Anna", false);
    meeting.miss("system", 40, 45);
    meeting.miss("microphone", 42, 48);
    meeting.miss("microphone", 55, 55);
    let transcript = kept::transcript(&meeting.1).unwrap();
    let speakers = transcript.segments.iter();
    let speakers: Vec<_> = speakers.map(|s| (s.id.0, s.speaker.as_deref())).collect();
    let second = Some("Speaker 2");
    assert_eq!(speakers[..2], [(1, Some("Ben")), (2, second)]);
    assert_eq!(speakers.last(), Some(&(3, None)), "a guess is no speaker");
    assert!(transcript.segments.last().unwrap().unclear);
    let missing = Duration::from_secs(40)..Duration::from_secs(48);
    assert_eq!(transcript.missing, [missing]);
}

#[test]
fn a_new_summary_waits_until_the_user_chooses() {
    let meeting = Meeting::new("waits");
    assert_eq!(Kept::of(&meeting.1).unwrap(), Kept::default());
    meeting.write(summary(), 7);
    let first = meeting.current();
    assert_eq!((first.id, first.is_edited()), (7, false));
    let change = Edit::Change {
        item: 2,
        words: words("Take the blue one", "", ""),
    };
    kept::edit(&meeting.1, 7, change).unwrap();

    // Also in the same millisecond, or after the clock went back.
    meeting.write(Summary::default(), 7);
    let kept = Kept::of(&meeting.1).unwrap();
    assert_eq!(texts(&kept.current.unwrap())[1], "Take the blue one");
    let next = kept.next.unwrap().id;
    assert!(next > 7);

    // A change that comes while the new one waits is not lost.
    kept::edit(&meeting.1, 7, Edit::Remove { item: 1 }).unwrap();
    kept::choose(&meeting.1, next, Choice::Discard).unwrap();
    let current = meeting.current();
    assert_eq!(texts(&current), ["Take the blue one", "Call Anna"]);
    assert!(current.is_edited() && Kept::of(&meeting.1).unwrap().next.is_none());

    meeting.write(summary(), 9);
    kept::choose(&meeting.1, 9, Choice::Use).unwrap();
    assert_eq!(texts(&meeting.current()).len(), 3);
    // The window still shows the old one.
    let late = kept::edit(&meeting.1, 7, Edit::Remove { item: 1 });
    assert!(late.is_err() && texts(&meeting.current()).len() == 3);
    assert!(kept::choose(&meeting.1, 9, Choice::Use).is_err());
}

#[test]
fn a_change_of_the_transcript_or_a_name_makes_it_outdated() {
    let meeting = Meeting::new("outdated");
    meeting.write(summary(), 1);
    assert!(!meeting.is_outdated());
    let rename = |name: &str| {
        let name = name.into();
        speakers::edit(&meeting.1, speakers::Edit::Rename { speaker: TWO, name }).unwrap();
    };
    rename("Ben");
    assert!(meeting.is_outdated());
    rename("");
    assert!(!meeting.is_outdated());
    meeting.miss("system", 40, 45);
    assert!(meeting.is_outdated());
    meeting.change("DELETE FROM missing");
    meeting.say(5, "system", 40, "One more thing.", false);
    assert!(meeting.is_outdated());
    // The old one does not become right by that.
    meeting.write(summary(), 2);
    kept::choose(&meeting.1, 2, Choice::Discard).unwrap();
    assert!(meeting.is_outdated() && meeting.current().id == 1);
}

#[test]
fn what_the_user_writes_has_no_warning_and_what_stays_keeps_its_own() {
    let meeting = Meeting::new("edits");
    meeting.write(summary(), 1);
    let doubts = |index: usize| meeting.current().items[index].doubts();
    assert_eq!(doubts(0), [""; 0]);
    assert_eq!(doubts(1), ["Not in the linked lines: “Oslo”."]);
    let ben = "The linked lines do not show that “Ben” has to do it.";
    assert_eq!(doubts(2), [ben]);

    let change = |item, text, owner, due| {
        let words = words(text, owner, due);
        kept::edit(&meeting.1, 1, Edit::Change { item, words })
    };
    change(2, "Take the red one from  Oslo\n", "", "").unwrap();
    assert_eq!(texts(&meeting.current())[1], "Take the red one from Oslo");
    assert_eq!(doubts(1).len(), 1, "a typo is no reason to trust the rest");
    change(2, "Take the red one", "nobody has this", "").unwrap();
    let decision = meeting.current().items[1].clone();
    assert!(decision.doubts().is_empty() && decision.owner.is_none() && decision.by == By::Both);
    assert_eq!(decision.claim.sources, [SegmentId(1)]);
    change(3, "Call Anna", "Ben", "Friday").unwrap();
    assert_eq!(doubts(2), [ben]);
    change(3, "Call Anna", "Clara", " ").unwrap();
    let task = meeting.current().items[2].clone();
    assert!(task.doubts().is_empty() && task.due.is_none());
    assert_eq!(task.owner.unwrap().text, "Clara");

    assert!(change(3, " \n ", "", "").is_err() && change(9, "No", "", "").is_err());
    let words = words("Paint the door", "", "May");
    let kind = Kind::Task;
    kept::edit(&meeting.1, 1, Edit::Add { kind, words }).unwrap();
    let added = meeting.current().items[3].clone();
    assert!((added.id, added.by) == (4, By::User) && added.doubts().is_empty());
    kept::edit(&meeting.1, 1, Edit::Remove { item: 4 }).unwrap();
    assert_eq!(meeting.current().shown().count(), 3);
    kept::edit(&meeting.1, 1, Edit::Restore { item: 4 }).unwrap();
    assert_eq!(meeting.current().shown().count(), 4);
}

#[test]
fn the_markdown_has_times_warnings_and_what_is_missing() {
    let meeting = Meeting::new("markdown");
    let mut hostile = summary();
    hostile.decisions[0].text = "1. **Take** <b>it</b> [now](x)".into();
    hostile.decisions[0].unsupported.clear();
    hostile.overview[0].support = Support::Unclear;
    hostile.missing = vec![Duration::from_secs(40)..Duration::from_secs(45)];
    meeting.write(hostile, 1);
    kept::edit(&meeting.1, 1, Edit::Remove { item: 9 }).unwrap_err();
    let text = kept::markdown(&meeting.1).unwrap();
    let body: Vec<_> = text
        .lines()
        .skip(4)
        .filter(|line| !line.is_empty())
        .collect();
    assert!(
        text.starts_with("# ")
            && body[0].starts_with(concat!("*A language model on ", computer!()))
    );
    assert_eq!(
        body[1..],
        [
            "*The transcript is incomplete, so this can miss something. Not in it: 0:40 to 0:45.*",
            "## Overview",
            "- They chose a color \\[0:10\\] *(Nobody was clearly heard there, so this can be wrong.)*",
            "## Decisions",
            "- 1\\. \\*\\*Take\\*\\* \\<b\\>it\\</b\\> \\[now\\](x) \\[0:10\\]",
            "## Tasks",
            "- [ ] Call Anna **Owner:** Ben. **Due:** not specified. \\[0:30\\] \
             *(The linked lines do not show that “Ben” has to do it.)*",
        ]
    );
    meeting.say(5, "system", 40, "One more thing.", false);
    assert!(kept::markdown(&meeting.1).unwrap().contains(kept::OUTDATED));
}

#[test]
fn only_a_transcript_that_does_not_grow_is_ready() {
    let meeting = Meeting::new("ready");
    assert!(kept::is_ready(&meeting.1).unwrap());
    meeting.1.resume().unwrap();
    assert_eq!(meeting.1.state().unwrap(), State::Processing);
    assert!(!kept::is_ready(&meeting.1).unwrap());
    meeting.1.fail("a test").unwrap();
    assert!(kept::is_ready(&meeting.1).unwrap());
    meeting.change("DELETE FROM segments");
    assert!(!kept::is_ready(&meeting.1).unwrap());
}

#[test]
fn a_summary_from_an_older_version_can_be_read() {
    let meeting = Meeting::new("old");
    let json = r#"{"current":{"id":1,"items":[{"id":1,"claim":{"text":"Yes"}}]}}"#;
    meeting.change(&format!("INSERT INTO notes VALUES ('summary', '{json}')"));
    assert_eq!(texts(&meeting.current()), ["Yes"]);
    assert!(meeting.is_outdated());
    // One that it cannot read, such as from a newer version, is not replaced.
    meeting.change("UPDATE notes SET json = '7' WHERE name = 'summary'");
    let transcript = kept::transcript(&meeting.1).unwrap();
    assert!(kept::add(&meeting.1, &transcript, summary(), 2).is_err());
    meeting.change(&format!(
        "UPDATE notes SET json = '{json}' WHERE json = '7'"
    ));
    assert_eq!(texts(&meeting.current()), ["Yes"]);
}
