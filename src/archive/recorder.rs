//! Writes a meeting to the disk while it records.

use std::fs::File;
use std::io::Write;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use super::record::FULL_SCALE;
use super::{Content, Ended, Gap, MeetingId, Record, State, time};
use crate::meeting::{Buffer, Event, HostTime, Track, Why};

/// If a buffer comes this much earlier or later than the samples before it say, the track gets a new
/// mark. So times stay right in a long meeting, although the clocks of two devices drift apart.
const SEAM: Duration = Duration::from_millis(10);

/// The most sound that a power failure can take. A process that ends takes none: macOS has it then.
const SYNC: Duration = Duration::from_secs(10);

pub struct Recorder {
    record: Record,
    start: HostTime,
    channels: Vec<Channel>,
    synced: Instant,
}

struct Channel {
    track: Track,
    file: File,
    samples: u64,
    /// The time and the number of the first sample since the last mark. `None` in a gap.
    sound: Option<(Duration, u64)>,
}

impl Recorder {
    /// `start` is zero on the clock of the meeting.
    pub fn new(record: Record, start: HostTime) -> Self {
        Self {
            record,
            start,
            channels: Vec::new(),
            synced: Instant::now(),
        }
    }

    pub fn id(&self) -> MeetingId {
        self.record.id()
    }

    /// Writes what happens on a track. After an error, call `end`.
    pub fn on(&mut self, event: &Event) -> Result<()> {
        match event {
            Event::Audio(buffer) => self.hear(buffer),
            Event::Dropped { track, from, .. } => self.gap(*track, *from, Gap::Dropped),
            Event::Off { track, at, why } => {
                let gap = match why {
                    Why::Paused => Gap::Paused,
                    Why::Muted => Gap::Muted,
                    Why::InputChanged => Gap::InputChanged,
                    Why::Lost(problem) => Gap::Lost(problem.clone()),
                    // `end` follows.
                    Why::Stopped => return Ok(()),
                };
                self.gap(*track, *at, gap)
            }
            // The sound that comes with it says so too.
            Event::On { .. } | Event::Silent { .. } | Event::Heard { .. } => Ok(()),
        }
    }

    fn hear(&mut self, buffer: &Buffer) -> Result<()> {
        let at = buffer.at - self.start;
        let Self { record, synced, .. } = self;
        let channel = channel(&mut self.channels, record, buffer.track)?;
        let expected = |(at, first)| at + time(channel.samples - first);
        if channel
            .sound
            .map(expected)
            .is_none_or(|expected| at.abs_diff(expected) > SEAM)
        {
            record.mark(buffer.track, at, &Content::Sound(channel.samples))?;
            channel.sound = Some((at, channel.samples));
        }
        let sample = |s: &f32| ((s * FULL_SCALE).round() as i16).to_le_bytes();
        let bytes: Vec<u8> = buffer.samples.iter().flat_map(sample).collect();
        let written = channel.file.write_all(&bytes);
        written.context("cannot write the audio of the meeting")?;
        channel.samples += buffer.samples.len() as u64;
        if synced.elapsed() >= SYNC {
            self.sync()?;
        }
        Ok(())
    }

    fn gap(&mut self, track: Track, at: HostTime, gap: Gap) -> Result<()> {
        let channel = channel(&mut self.channels, &self.record, track)?;
        channel.sound = None;
        let at = at - self.start;
        self.record.mark(track, at, &Content::Gap(gap))
    }

    fn sync(&mut self) -> Result<()> {
        for channel in &self.channels {
            let synced = channel.file.sync_data();
            synced.context("cannot write the audio of the meeting")?;
        }
        self.synced = Instant::now();
        Ok(())
    }

    /// Ends the recording at this time. The transcript is still to be finished.
    pub fn end(mut self, at: HostTime, ended: Ended) -> Result<Record> {
        // If the disk fails, the rest can still be saved.
        let synced = self.sync();
        let length = (at - self.start).max(self.record.meeting()?.length);
        self.record.end(length, ended, State::Processing)?;
        synced?;
        Ok(self.record)
    }
}

/// The channel of a track, whose file comes with its first event.
fn channel<'a>(
    channels: &'a mut Vec<Channel>,
    record: &Record,
    track: Track,
) -> Result<&'a mut Channel> {
    let known = channels.iter().position(|channel| channel.track == track);
    let index = match known {
        Some(index) => index,
        None => {
            channels.push(Channel {
                track,
                file: record.add_track(track)?,
                samples: 0,
                sound: None,
            });
            channels.len() - 1
        }
    };
    Ok(&mut channels[index])
}
