//! Keeps meetings on this Mac, apart from the history of dictations.
//!
//! Each meeting has a folder with everything about it, so deleting the folder deletes the meeting.
//! In it is a file of samples for each track, which only grows, and a small database that says when
//! they were heard, how far they are transcribed, and the text. `docs/meetings.md` has the reasons.
//!
//! The process can end at any moment. What the database says is then still true, and the sound that is
//! in a file after the last mark belongs to that mark. So nothing is repaired, only read again.

mod record;
mod recorder;
mod transcript;

use std::fs::{self, DirBuilder};
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub use self::record::Record;
pub use self::recorder::Recorder;
pub use self::transcript::{Heard, Read, Step, Transcript};
use crate::audio::Clip;
use crate::meeting::Track;

/// When the meeting began, in milliseconds since 1970. No two meetings have the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct MeetingId(pub u64);

/// Means the same segment of a meeting for as long as the meeting exists, and never another one.
/// Each meeting counts for itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SegmentId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Meeting {
    pub id: MeetingId,
    pub state: State,
    /// Why it failed.
    pub problem: Option<String>,
    /// Why the recording ended. `None` while it goes on.
    pub ended: Option<Ended>,
    /// From the start to the end, with the pauses. All other times count from the start too.
    pub length: Duration,
    /// Up to here, all tracks are transcribed, apart from what is missing.
    pub settled: Duration,
    /// The number of [`Missing`] parts.
    pub missing: usize,
    /// The bytes of audio that are still there.
    pub audio: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Recording,
    /// The process ended before the transcript was complete. It can go on, or be deleted.
    Interrupted,
    /// The recording has ended, and the rest is transcribed.
    Processing,
    /// All is transcribed, apart from what is missing.
    Done,
    /// The transcript cannot go on. Another try may work.
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Ended {
    /// By the user.
    Stopped,
    /// The disk was full or did not work.
    Disk,
    /// The process ended.
    Interrupted,
}

/// A part of a track, with one reason for what is in it. The parts of a track follow each other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub start: Duration,
    pub end: Duration,
    pub content: Content,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    /// The number of its first sample in the track, see [`Record::sound`].
    Sound(u64),
    Gap(Gap),
}

/// Why a track has no sound.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Gap {
    Paused,
    Muted,
    InputChanged,
    /// The input failed, with the reason for the user.
    Lost(String),
    /// This Mac was too slow.
    Dropped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub id: SegmentId,
    pub track: Track,
    pub start: Duration,
    pub end: Duration,
    pub text: String,
    /// Nobody was clearly heard there. Whisper may have made this up for noise or music, or somebody
    /// is far away. Show it as doubtful, and do not summarize it as if it were said.
    pub unclear: bool,
}

/// A part with sound that could not be transcribed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    pub track: Track,
    pub start: Duration,
    pub end: Duration,
    /// The number of its first sample, and of the samples from there on.
    pub first: u64,
    pub samples: u64,
    pub why: String,
}

/// How long the disk has room for the audio of a meeting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    Enough,
    /// Only for this long.
    Low(Duration),
    Full,
}

impl Room {
    /// Two tracks at 16 kHz with 2 bytes for a sample: 230 MB for an hour.
    pub const BYTES_PER_SECOND: u64 = 2 * 2 * Clip::RATE as u64;
    /// Stays free for macOS, other apps and the transcript.
    const RESERVE: u64 = 250_000_000;
    const EARLY: Duration = Duration::from_secs(2 * 60 * 60);

    fn of(free: u64) -> Self {
        let left = free.saturating_sub(Self::RESERVE) / Self::BYTES_PER_SECOND;
        match Duration::from_secs(left) {
            Duration::ZERO => Self::Full,
            left if left < Self::EARLY => Self::Low(left),
            _ => Self::Enough,
        }
    }
}

/// The folder with all meetings.
#[derive(Clone, Debug)]
pub struct Archive(PathBuf);

/// A folder with one of these endings is not a meeting yet, or no longer.
const NEW: &str = "new";
const DELETED: &str = "deleted";

impl Archive {
    pub fn new(dir: PathBuf) -> Self {
        Self(dir)
    }

    pub fn dir(&self) -> &Path {
        &self.0
    }

    /// Finishes what the last process began to delete, and returns the meetings that it left behind,
    /// now [`State::Interrupted`]. Call it once, before anything else uses the archive.
    pub fn recover(&self) -> Result<Vec<MeetingId>> {
        let mut interrupted = Vec::new();
        for id in self.ids()? {
            // One that cannot be read or written stays as it is, and must not hold up the others.
            // `list` or `Record::resume` tells why.
            let Ok(record) = self.open(id) else {
                continue;
            };
            if let Ok(true) = record.interrupt() {
                if record.is_empty()? {
                    drop(record);
                    self.delete(id)?;
                } else {
                    interrupted.push(id);
                }
            }
        }
        for path in self.folders()? {
            let end = path.extension();
            if end.is_some_and(|end| end == NEW || end == DELETED) {
                remove(&path)?;
            }
        }
        Ok(interrupted)
    }

    /// Starts a meeting now.
    pub fn create(&self) -> Result<Record> {
        let cannot = || format!("cannot save a meeting in {}", self.0.display());
        private(true).create(&self.0).with_context(cannot)?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let mut id = MeetingId(now.map_or(0, |now| now.as_millis() as u64));
        while self.path(id).exists() {
            id.0 += 1;
        }
        let new = self.path(id).with_extension(NEW);
        private(false).create(&new).with_context(cannot)?;
        Record::create(&new).with_context(cannot)?;
        fs::rename(&new, self.path(id)).with_context(cannot)?;
        self.open(id)
    }

    pub fn open(&self, id: MeetingId) -> Result<Record> {
        Record::open(id, self.path(id))
    }

    /// The newest first. One that cannot be read has failed.
    pub fn list(&self) -> Result<Vec<Meeting>> {
        let mut ids = self.ids()?;
        ids.reverse();
        let read = |id| {
            let meeting = self.open(id).and_then(|record| record.meeting());
            meeting.unwrap_or_else(|error| Meeting {
                id,
                state: State::Failed,
                problem: Some(format!("{error:#}")),
                ended: None,
                length: Duration::ZERO,
                settled: Duration::ZERO,
                missing: 0,
                audio: 0,
            })
        };
        // It can be deleted meanwhile.
        let exists = |meeting: &Meeting| self.path(meeting.id).exists();
        Ok(ids.into_iter().map(read).filter(exists).collect())
    }

    /// Removes everything about the meeting. Nothing may use it any more. If this is cut off, the
    /// meeting is gone, and `recover` removes the rest.
    pub fn delete(&self, id: MeetingId) -> Result<()> {
        let gone = self.path(id).with_extension(DELETED);
        match fs::rename(self.path(id), &gone) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            renamed => renamed.context("cannot delete the meeting")?,
        }
        remove(&gone)
    }

    /// The segments that have a word starting with each word of `query`, of the newest meeting first.
    pub fn search(&self, query: &str) -> Result<Vec<(MeetingId, Segment)>> {
        let mut found = Vec::new();
        for id in self.ids()?.into_iter().rev() {
            // One that cannot be read, or was just deleted, must not hide the others. `list` tells why.
            let segments = self.open(id).and_then(|record| record.search(query));
            let segments = segments.into_iter().flatten();
            found.extend(segments.map(|segment| (id, segment)));
        }
        Ok(found)
    }

    /// Looks at the disk with the archive.
    pub fn room(&self) -> Result<Room> {
        // The folder may not exist yet.
        let exists = |path: &&Path| path.exists();
        let path = self.0.ancestors().find(exists).unwrap_or(Path::new("/"));
        let name = std::ffi::CString::new(path.as_os_str().as_bytes())?;
        let mut disk = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        // SAFETY: both pointers are valid, and `disk` is written if it returns 0.
        let disk = unsafe {
            if libc::statvfs(name.as_ptr(), disk.as_mut_ptr()) != 0 {
                let error = std::io::Error::last_os_error();
                return Err(error).context("cannot see how much room the disk has");
            }
            disk.assume_init()
        };
        Ok(Room::of(u64::from(disk.f_bavail) * disk.f_frsize))
    }

    fn path(&self, id: MeetingId) -> PathBuf {
        self.0.join(id.0.to_string())
    }

    /// The oldest first.
    fn ids(&self) -> Result<Vec<MeetingId>> {
        let folders = self.folders()?;
        let id = |path: &PathBuf| Some(MeetingId(path.file_name()?.to_str()?.parse().ok()?));
        let mut ids: Vec<_> = folders.iter().filter_map(id).collect();
        ids.sort();
        Ok(ids)
    }

    fn folders(&self) -> Result<Vec<PathBuf>> {
        let files = match fs::read_dir(&self.0) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            files => files.with_context(|| format!("cannot read {}", self.0.display()))?,
        };
        Ok(files
            .map(|file| Ok(file?.path()))
            .collect::<std::io::Result<_>>()?)
    }
}

/// Only this user may read it.
fn private(parents: bool) -> DirBuilder {
    let mut builder = DirBuilder::new();
    builder.mode(0o700).recursive(parents);
    builder
}

fn remove(path: &Path) -> Result<()> {
    fs::remove_dir_all(path).with_context(|| format!("cannot remove {}", path.display()))
}

const TRACKS: [Track; 2] = [Track::Microphone, Track::System];

/// The time that this many samples take.
fn time(samples: u64) -> Duration {
    Duration::from_nanos(samples * 1_000_000_000 / u64::from(Clip::RATE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warns_before_the_disk_is_full() {
        let hour = Room::BYTES_PER_SECOND * 3600;
        assert_eq!(hour, 230_400_000);
        for (free, room) in [
            (0, Room::Full),
            (Room::RESERVE, Room::Full),
            (Room::RESERVE + hour, Room::Low(Duration::from_secs(3600))),
            (Room::RESERVE + 2 * hour, Room::Enough),
        ] {
            assert_eq!(Room::of(free), room, "{free} bytes free");
        }
    }
}
