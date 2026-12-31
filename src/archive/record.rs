//! One meeting on the disk.

use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, Transaction, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{
    Content, Ended, Gap, Meeting, MeetingId, Missing, Part, Segment, SegmentId, State, TRACKS, time,
};
use crate::audio::Clip;
use crate::live;
use crate::meeting::Track;

/// All times are nanoseconds since the start of the meeting.
///
/// A row of `marks` says what a track has from then on, until its next row: sound from this sample
/// on, or a gap. It is written before the sound, so all sound in the file has a mark.
///
/// `tracks.passed` is the first sample that the transcript has not read yet, and `settled` is its time.
///
/// `tracks.samples` and `meeting.length` are null while the meeting records. The length of the file
/// is the number then.
///
/// `AUTOINCREMENT` never gives an ID again. SQLite overwrites a note that is replaced only with
/// `secure_delete`.
const SCHEMA: &str = "
    BEGIN;
    CREATE TABLE meeting (
        state TEXT NOT NULL, problem TEXT, ended TEXT, length INTEGER, audio INTEGER NOT NULL);
    INSERT INTO meeting(state, audio) VALUES ('\"recording\"', 1);
    CREATE TABLE tracks (
        track TEXT PRIMARY KEY, settled INTEGER NOT NULL, passed INTEGER NOT NULL, samples INTEGER);
    CREATE TABLE marks (
        id INTEGER PRIMARY KEY, track TEXT NOT NULL, at INTEGER NOT NULL, sample INTEGER, gap TEXT);
    CREATE INDEX sounds ON marks(track, sample);
    CREATE TABLE segments (
        id INTEGER PRIMARY KEY AUTOINCREMENT, track TEXT NOT NULL,
        start INTEGER NOT NULL, end INTEGER NOT NULL, text TEXT NOT NULL,
        unclear INTEGER NOT NULL);
    CREATE TABLE missing (
        id INTEGER PRIMARY KEY, track TEXT NOT NULL,
        start INTEGER NOT NULL, end INTEGER NOT NULL,
        first INTEGER NOT NULL, samples INTEGER NOT NULL, why TEXT NOT NULL);
    CREATE TABLE notes (name TEXT PRIMARY KEY, json TEXT NOT NULL);
    CREATE VIRTUAL TABLE words USING fts5(text, content = 'segments', content_rowid = 'id');
    CREATE TRIGGER added AFTER INSERT ON segments BEGIN
        INSERT INTO words(rowid, text) VALUES (new.id, new.text);
    END;
    PRAGMA user_version = 1;
    COMMIT;
";
const VERSION: i64 = 1;

const DATABASE: &str = "meeting.sqlite3";

const SEGMENT: &str = "SELECT id, track, start, end, text, unclear FROM segments";

/// How far the transcript of a track is.
#[derive(Clone, Copy)]
pub(super) struct Settled {
    pub time: Duration,
    /// The samples before that time.
    pub passed: u64,
}

/// A meeting on the disk. Several can be open for the same one, also in other threads.
pub struct Record {
    id: MeetingId,
    dir: PathBuf,
    connection: Connection,
}

impl Record {
    /// Makes the files of a new meeting in this folder.
    pub(super) fn create(dir: &Path) -> Result<()> {
        // SQLite gives its journal the same permissions.
        new_file(&dir.join(DATABASE))?;
        Ok(connect(dir)?.execute_batch(SCHEMA)?)
    }

    pub(super) fn open(id: MeetingId, dir: PathBuf) -> Result<Self> {
        let connection = connect(&dir).context("cannot open the meeting")?;
        let version = "PRAGMA user_version";
        let version: i64 = connection
            .query_row(version, [], |row| row.get(0))
            .context("cannot read the meeting")?;
        ensure!(
            version == VERSION,
            "the meeting is damaged, or from another version of RYM"
        );
        Ok(Self {
            id,
            dir,
            connection,
        })
    }

    pub fn id(&self) -> MeetingId {
        self.id
    }

    pub fn meeting(&self) -> Result<Meeting> {
        // All from the same moment.
        let reading = self.connection.unchecked_transaction()?;
        let (state, problem, ended) =
            reading.query_row("SELECT state, problem, ended FROM meeting", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
        let settled = "SELECT coalesce(min(settled), 0) FROM tracks";
        let missing = "SELECT count(*) FROM missing";
        let mut audio = 0;
        for track in self.tracks()? {
            audio += match self.path(track).metadata() {
                Err(error) if error.kind() == ErrorKind::NotFound => 0,
                file => file?.len(),
            };
        }
        Ok(Meeting {
            id: self.id,
            state,
            problem,
            ended,
            length: self.length()?,
            settled: reading.query_row(settled, [], |row| duration(row, 0))?,
            missing: reading.query_row(missing, [], |row| row.get(0))?,
            audio,
        })
    }

    pub fn state(&self) -> Result<State> {
        let state = "SELECT state FROM meeting";
        Ok(self.connection.query_row(state, [], |row| row.get(0))?)
    }

    /// The tracks that have recorded.
    pub fn tracks(&self) -> Result<Vec<Track>> {
        self.rows("SELECT track FROM tracks ORDER BY track", [], |row| {
            row.get(0)
        })
    }

    /// What a track has from its first sound to the end of the meeting.
    pub fn parts(&self, track: Track) -> Result<Vec<Part>> {
        let end = self.length()?;
        let samples = self.samples(track)?;
        let marks = "SELECT at, sample, gap FROM marks WHERE track = ?1 ORDER BY id";
        let marks: Vec<(Duration, Option<u64>, Option<Gap>)> =
            self.rows(marks, [track], |row| {
                Ok((duration(row, 0)?, row.get(1)?, row.get(2)?))
            })?;
        let mut parts = Vec::new();
        for (index, (start, sample, gap)) in marks.iter().enumerate() {
            let later = &marks[index + 1..];
            let (end, content) = if let Some(first) = sample {
                let next = later.iter().find_map(|(_, sample, _)| *sample);
                let next = next.unwrap_or(samples).min(samples);
                let end = *start + time(next.saturating_sub(*first));
                (end, Content::Sound(*first))
            } else {
                let next = later.first().map_or(end, |(at, ..)| *at);
                (next, Content::Gap(gap.clone().unwrap_or(Gap::Dropped)))
            };
            if end > *start {
                parts.push(Part {
                    start: *start,
                    end,
                    content,
                });
            }
        }
        Ok(parts)
    }

    /// At most this many samples from this one on, and when the first was heard. They are from one
    /// part, so there can be fewer. `None` if there are no more yet. Fails if the audio was deleted.
    pub fn sound(
        &self,
        track: Track,
        first: u64,
        most: usize,
    ) -> Result<Option<(Duration, Vec<f32>)>> {
        // Before the marks, which are written before the sound.
        let samples = self.samples(track)?;
        if first >= samples {
            return Ok(None);
        }
        let part = "SELECT at, sample FROM marks WHERE track = ?1 AND sample <= ?2
            ORDER BY sample DESC, id DESC LIMIT 1";
        let (at, start): (Duration, u64) =
            self.connection
                .query_row(part, params![track, first], |row| {
                    Ok((duration(row, 0)?, row.get(1)?))
                })?;
        let next = "SELECT min(sample) FROM marks WHERE track = ?1 AND sample > ?2";
        let next: Option<u64> = self
            .connection
            .query_row(next, params![track, first], |row| row.get(0))?;
        let end = next
            .unwrap_or(samples)
            .min(samples)
            .min(first + most as u64);
        let mut bytes = vec![0; (end - first) as usize * 2];
        File::open(self.path(track))
            .and_then(|file| file.read_exact_at(&mut bytes, first * 2))
            .context("cannot read the audio of the meeting")?;
        let (samples, _) = bytes.as_chunks::<2>();
        let samples = samples
            .iter()
            .map(|&s| f32::from(i16::from_le_bytes(s)) / FULL_SCALE);
        Ok(Some((at + time(first - start), samples.collect())))
    }

    /// The first sample that was heard at this time or later.
    pub fn sample_at(&self, track: Track, at: Duration) -> Result<u64> {
        // Before the parts, because there can be more sound after that.
        let samples = self.samples(track)?;
        for part in self.parts(track)? {
            if let Content::Sound(first) = part.content
                && part.end > at
            {
                let into = at.saturating_sub(part.start).as_secs_f64();
                return Ok(first + (into * f64::from(Clip::RATE)).round() as u64);
            }
        }
        Ok(samples)
    }

    /// In the order of their start.
    pub fn segments(&self) -> Result<Vec<Segment>> {
        self.rows(&format!("{SEGMENT} ORDER BY start, id"), [], segment)
    }

    pub fn missing(&self) -> Result<Vec<Missing>> {
        let missing =
            "SELECT track, start, end, why, first, samples FROM missing ORDER BY start, id";
        self.rows(missing, [], |row| {
            Ok(Missing {
                track: row.get(0)?,
                start: duration(row, 1)?,
                end: duration(row, 2)?,
                why: row.get(3)?,
                first: row.get(4)?,
                samples: row.get(5)?,
            })
        })
    }

    /// The segments that have a word starting with each word of `query`.
    pub fn search(&self, query: &str) -> Result<Vec<Segment>> {
        let words = query.split_whitespace();
        let words: Vec<_> = words
            .map(|word| format!("\"{}\"*", word.replace('"', "\"\"")))
            .collect();
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let found = format!(
            "{SEGMENT} WHERE id IN (SELECT rowid FROM words WHERE words MATCH ?1) ORDER BY start, id"
        );
        self.rows(&found, [words.join(" ")], segment)
    }

    /// What another feature keeps about the meeting under this name. It goes with the meeting.
    pub fn note<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        let note = "SELECT json FROM notes WHERE name = ?1";
        let json: Option<String> = self
            .connection
            .query_row(note, [name], |row| row.get(0))
            .optional()?;
        // The error of `serde_json` can quote the text.
        json.map(|json| {
            serde_json::from_str(&json)
                .ok()
                .context("cannot use a note")
        })
        .transpose()
    }

    pub fn set_note<T: Serialize>(&self, name: &str, value: &T) -> Result<()> {
        let set = "INSERT OR REPLACE INTO notes(name, json) VALUES (?1, ?2)";
        self.connection
            .execute(set, params![name, serde_json::to_string(value)?])?;
        Ok(())
    }

    /// Goes on with a transcript that was interrupted, has failed or misses parts.
    pub fn resume(&self) -> Result<()> {
        self.interrupt()?;
        self.set_state(State::Processing, None)
    }

    pub fn fail(&self, problem: &str) -> Result<()> {
        self.set_state(State::Failed, Some(problem))
    }

    /// Ends the processing. Deletes the audio unless it is to be kept, or a part is missing: that part
    /// has no other copy.
    pub fn finish(&self, keep_audio: bool) -> Result<()> {
        let done = "UPDATE meeting SET state = ?1, problem = NULL,
            audio = audio AND (?2 OR EXISTS (SELECT 1 FROM missing))";
        self.connection
            .execute(done, params![State::Done, keep_audio])?;
        self.remove_unwanted_audio()
    }

    /// Deletes only the audio. The transcript stays.
    pub fn delete_audio(&self) -> Result<()> {
        self.connection
            .execute("UPDATE meeting SET audio = 0", [])?;
        self.remove_unwanted_audio()
    }

    /// The database knows first. So if this is cut off, the next process can finish it.
    fn remove_unwanted_audio(&self) -> Result<()> {
        let keeps = "SELECT audio FROM meeting";
        if self.connection.query_row(keeps, [], |row| row.get(0))? {
            return Ok(());
        }
        for track in TRACKS {
            match std::fs::remove_file(self.path(track)) {
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                removed => removed.context("cannot delete the audio of the meeting")?,
            }
        }
        Ok(())
    }

    /// Ends what a process that is gone has left unfinished. Returns whether there was something.
    pub(super) fn interrupt(&self) -> Result<bool> {
        self.remove_unwanted_audio()?;
        match self.state()? {
            State::Recording => self.end(self.length()?, Ended::Interrupted, State::Interrupted)?,
            State::Processing => self.set_state(State::Interrupted, None)?,
            State::Interrupted | State::Done | State::Failed => return Ok(false),
        }
        Ok(true)
    }

    /// Ends the recording.
    pub(super) fn end(&self, length: Duration, ended: Ended, state: State) -> Result<()> {
        let saving = self.begin()?;
        for track in self.tracks()? {
            let samples = self.samples(track)?;
            saving.execute(
                "UPDATE tracks SET samples = ?2 WHERE track = ?1",
                params![track, samples],
            )?;
        }
        saving.execute(
            "UPDATE meeting SET length = ?1, ended = ?2, state = ?3",
            params![nanos(length), ended, state],
        )?;
        Ok(saving.commit()?)
    }

    pub fn is_empty(&self) -> Result<bool> {
        for track in self.tracks()? {
            if self.samples(track)? > 0 {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Opens the file of a track for the only one who writes it.
    pub(super) fn add_track(&self, track: Track) -> Result<File> {
        let file = new_file(&self.path(track))?;
        let add = "INSERT INTO tracks(track, settled, passed) VALUES (?1, 0, 0)";
        self.connection.execute(add, [track])?;
        Ok(file)
    }

    pub(super) fn mark(&self, track: Track, at: Duration, content: &Content) -> Result<()> {
        let (sample, gap) = match content {
            Content::Sound(first) => (Some(first), None),
            Content::Gap(gap) => (None, Some(gap)),
        };
        self.connection.execute(
            "INSERT INTO marks(track, at, sample, gap) VALUES (?1, ?2, ?3, ?4)",
            params![track, nanos(at), sample, gap],
        )?;
        Ok(())
    }

    pub(super) fn settled(&self, track: Track) -> Result<Settled> {
        let settled = "SELECT settled, passed FROM tracks WHERE track = ?1";
        Ok(self.connection.query_row(settled, [track], |row| {
            Ok(Settled {
                time: duration(row, 0)?,
                passed: row.get(1)?,
            })
        })?)
    }

    /// Adds what was read until `settled`, or that it could not be read. Never one without the other,
    /// so a reader who starts at `settled` reads nothing twice.
    pub(super) fn settle(
        &self,
        track: Track,
        settled: Settled,
        stable: &[(live::Segment, bool)],
        missing: Option<&Missing>,
    ) -> Result<()> {
        let saving = self.begin()?;
        add_segments(&saving, track, stable)?;
        if let Some(part) = missing {
            let (start, end) = (nanos(part.start), nanos(part.end));
            saving.execute(
                "INSERT INTO missing(track, start, end, first, samples, why)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![track, start, end, part.first, part.samples, part.why],
            )?;
        }
        saving.execute(
            "UPDATE tracks SET settled = ?2, passed = ?3 WHERE track = ?1",
            params![track, nanos(settled.time), settled.passed],
        )?;
        Ok(saving.commit()?)
    }

    /// Replaces a missing part with its text.
    pub(super) fn found(&self, missing: &Missing, text: &[(live::Segment, bool)]) -> Result<()> {
        let saving = self.begin()?;
        let was_missing = saving.execute(
            "DELETE FROM missing WHERE track = ?1 AND first = ?2",
            params![missing.track, missing.first],
        )?;
        if was_missing > 0 {
            add_segments(&saving, missing.track, text)?;
        }
        Ok(saving.commit()?)
    }

    pub(super) fn path(&self, track: Track) -> PathBuf {
        self.dir.join(name(track)).with_extension("pcm")
    }

    fn set_state(&self, state: State, problem: Option<&str>) -> Result<()> {
        let set = "UPDATE meeting SET state = ?1, problem = ?2";
        self.connection.execute(set, params![state, problem])?;
        Ok(())
    }

    /// While it records, up to the last sound or mark.
    fn length(&self) -> Result<Duration> {
        let length = "SELECT length FROM meeting";
        let length: Option<i64> = self.connection.query_row(length, [], |row| row.get(0))?;
        if let Some(length) = length {
            return Ok(Duration::from_nanos(length as u64));
        }
        let last = "SELECT coalesce(max(at), 0) FROM marks";
        let mut end = self
            .connection
            .query_row(last, [], |row| duration(row, 0))?;
        for track in self.tracks()? {
            let part = "SELECT at, sample FROM marks WHERE track = ?1 AND sample IS NOT NULL
                ORDER BY id DESC LIMIT 1";
            let part: Option<(Duration, u64)> = self
                .connection
                .query_row(part, [track], |row| Ok((duration(row, 0)?, row.get(1)?)))
                .optional()?;
            if let Some((at, first)) = part {
                end = end.max(at + time(self.samples(track)?.saturating_sub(first)));
            }
        }
        Ok(end)
    }

    /// The number of samples of a track. After a crash of the Mac, the file can have fewer than the
    /// marks say.
    fn samples(&self, track: Track) -> Result<u64> {
        let samples = "SELECT samples FROM tracks WHERE track = ?1";
        let samples: Option<u64> = self
            .connection
            .query_row(samples, [track], |row| row.get(0))?;
        if let Some(samples) = samples {
            return Ok(samples);
        }
        let file = self.path(track).metadata();
        Ok(file.context("cannot find the audio of the meeting")?.len() / 2)
    }

    fn begin(&self) -> Result<Transaction<'_>> {
        // At once for writing. Two that first only read would wait for each other.
        let immediate = rusqlite::TransactionBehavior::Immediate;
        Ok(Transaction::new_unchecked(&self.connection, immediate)?)
    }

    fn rows<T>(
        &self,
        select: &str,
        params: impl rusqlite::Params,
        read: impl FnMut(&Row) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>> {
        let mut select = self.connection.prepare_cached(select)?;
        let rows = select.query_map(params, read)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

/// The sample that a value of 1.0 would have.
pub(super) const FULL_SCALE: f32 = 32768.0;

fn connect(dir: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = Connection::open_with_flags(dir.join(DATABASE), flags)?;
    // The others hold the file for some milliseconds, unless the disk is busy.
    connection.busy_timeout(Duration::from_secs(20))?;
    // Without `fullfsync`, a power failure can undo writes in another order than they were made.
    connection.execute_batch("PRAGMA secure_delete = ON; PRAGMA fullfsync = ON")?;
    Ok(connection)
}

/// Only this user may read it.
fn new_file(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    let file = options.append(true).create_new(true).mode(0o600).open(path);
    file.with_context(|| format!("cannot create {}", path.display()))
}

fn add_segments(
    saving: &Transaction,
    track: Track,
    segments: &[(live::Segment, bool)],
) -> Result<()> {
    let add = "INSERT INTO segments(track, start, end, text, unclear) VALUES (?1, ?2, ?3, ?4, ?5)";
    let mut add = saving.prepare_cached(add)?;
    for (segment, unclear) in segments {
        let (start, end) = (nanos(segment.start), nanos(segment.end));
        add.execute(params![track, start, end, segment.text, unclear])?;
    }
    Ok(())
}

fn segment(row: &Row) -> rusqlite::Result<Segment> {
    Ok(Segment {
        id: SegmentId(row.get(0)?),
        track: row.get(1)?,
        start: duration(row, 2)?,
        end: duration(row, 3)?,
        text: row.get(4)?,
        unclear: row.get(5)?,
    })
}

fn nanos(time: Duration) -> i64 {
    time.as_nanos() as i64
}

fn duration(row: &Row, index: usize) -> rusqlite::Result<Duration> {
    Ok(Duration::from_nanos(row.get(index)?))
}

fn name(track: Track) -> &'static str {
    match track {
        Track::Microphone => "microphone",
        Track::System => "system",
    }
}

impl ToSql for Track {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        name(*self).to_sql(to)
    }
}

impl FromSql for Track {
    fn column_result(value: ValueRef) -> FromSqlResult<Self> {
        let text = value.as_str()?;
        let track = TRACKS.into_iter().find(|track| name(*track) == text);
        track.ok_or(FromSqlError::InvalidType)
    }
}

/// These have the same names in the database as in JSON.
macro_rules! as_json {
    ($($type:ty),*) => {$(
        impl ToSql for $type {
            fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
                let json = serde_json::to_string(self);
                json.map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))?.to_sql(to)
            }
        }

        impl FromSql for $type {
            fn column_result(value: ValueRef) -> FromSqlResult<Self> {
                serde_json::from_str(value.as_str()?).map_err(|error| FromSqlError::Other(error.into()))
            }
        }
    )*};
}
as_json!(State, Ended, Gap);
