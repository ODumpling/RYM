//! The inputs of a meeting on real hardware, from PulseAudio, or from PipeWire in its place.
//!
//! What all apps play comes from the monitor of the output, a source that hears what the output gets.

use std::ffi::{CStr, CString};
use std::io::Read;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use pulseaudio::protocol::stream::{BufferAttr, StreamFlags};
use pulseaudio::protocol::{
    self, ChannelMap, Command, CreateRecordStreamReply, DEFAULT_SINK, DEFAULT_SOURCE, GetSinkInfo,
    GetSourceInfo, Prop, Props, RecordStreamParams, SampleFormat, SampleSpec, SinkInfo,
    SinkInputInfoList, SourceInfo, SourceOutputInfoList,
};

use super::pulse::Pulse;
use crate::meeting::{AudioUser, HostTime, Inputs, Opened, Sink, Track};

/// The server turns the sound of every device into this. Most have it already.
const RATE: u32 = 48_000;
/// How much sound comes at a time.
const PIECE: Duration = Duration::from_millis(20);

/// The microphone, and what the default output plays.
pub struct Devices {
    /// Returns the ID of an [`InputDevice`](crate::audio::InputDevice). The meeting changes over when this
    /// does. The default input stands in while that one is not connected.
    pub microphone: Box<dyn Fn() -> Option<String> + Send>,
}

/// A source of sound that is there now.
struct Found {
    /// Another one each time that it is connected.
    index: u32,
    /// For the user.
    name: String,
}

/// Linux asks nobody.
pub fn ask_for_system_audio() -> Result<()> {
    Ok(())
}

impl Inputs for Devices {
    fn current(&mut self, track: Track) -> Option<u64> {
        let found = self.find(&mut Pulse::connect().ok()?, track).ok()?;
        Some(found.index.into())
    }

    fn open(&mut self, track: Track, sink: Sink) -> Result<Opened> {
        let mut pulse = Pulse::connect()?;
        let found = self.find(&mut pulse, track)?;
        let recording = Recording::start(pulse, found.index, sink)
            .with_context(|| format!("cannot start {}", found.name))?;
        Ok(Opened {
            name: found.name,
            rate: RATE,
            guard: Box::new(recording),
        })
    }

    fn is_playing(&mut self) -> bool {
        let played = || Pulse::connect()?.ask::<SinkInputInfoList>(Command::GetSinkInputInfoList);
        played().is_ok_and(|played| played.iter().any(|input| !input.corked))
    }
}

/// Hears nothing. Leaves out a paused stream, and one that does not say whose it is.
pub fn audio_users() -> Vec<AudioUser> {
    let streams = || -> Result<Vec<(Props, [bool; 2])>> {
        let mut pulse = Pulse::connect()?;
        let inputs: SourceOutputInfoList = pulse.ask(Command::GetSourceOutputInfoList)?;
        let outputs: SinkInputInfoList = pulse.ask(Command::GetSinkInputInfoList)?;
        let inputs = inputs.into_iter().filter(|stream| !stream.corked);
        let outputs = outputs.into_iter().filter(|stream| !stream.corked);
        let inputs = inputs.map(|stream| (stream.props, [true, false]));
        Ok(inputs
            .chain(outputs.map(|stream| (stream.props, [false, true])))
            .collect())
    };
    let user = |(about, [input, output]): (Props, [bool; 2])| {
        let program = CStr::from_bytes_with_nul(about.get(Prop::ApplicationProcessBinary)?).ok()?;
        Some(AudioUser {
            app: program.to_str().ok()?.to_owned(),
            input,
            output,
        })
    };
    let streams = streams().unwrap_or_default();
    streams.into_iter().filter_map(user).collect()
}

impl Devices {
    fn find(&self, pulse: &mut Pulse, track: Track) -> Result<Found> {
        match track {
            Track::Microphone => {
                let chosen = (self.microphone)().and_then(|id| CString::new(id).ok());
                let input = chosen.and_then(|id| source(pulse, id).ok());
                let input = input.map_or_else(|| source(pulse, DEFAULT_SOURCE.to_owned()), Ok);
                let input = input.ok().filter(|input| {
                    // PulseAudio takes what an output plays for the default input if there is no other.
                    input.monitor_of_sink_index.is_none()
                });
                let input = input.context("no microphone; connect or enable one")?;
                Ok(Found {
                    index: input.index,
                    name: text(input.description.unwrap_or(input.name)),
                })
            }
            Track::System => {
                let output: SinkInfo = pulse
                    .ask(Command::GetSinkInfo(GetSinkInfo {
                        index: None,
                        name: Some(DEFAULT_SINK.to_owned()),
                    }))
                    .context("nothing can play sound")?;
                let index = output.monitor_source_index;
                Ok(Found {
                    index: index.context("RYM cannot hear this output")?,
                    name: "System audio".to_owned(),
                })
            }
        }
    }
}

fn source(pulse: &mut Pulse, name: CString) -> Result<SourceInfo> {
    pulse.ask(Command::GetSourceInfo(GetSourceInfo {
        index: None,
        name: Some(name),
    }))
}

fn text(name: CString) -> String {
    name.to_string_lossy().into_owned()
}

/// A stream with a connection and a thread of its own, until this is dropped.
struct Recording(UnixStream);

impl Recording {
    fn start(mut pulse: Pulse, source: u32, sink: Sink) -> Result<Self> {
        let piece = (PIECE.as_secs_f64() * f64::from(RATE)) as u32 * size_of::<f32>() as u32;
        let stream: CreateRecordStreamReply =
            pulse.ask(Command::CreateRecordStream(RecordStreamParams {
                sample_spec: SampleSpec {
                    format: SampleFormat::Float32Le,
                    channels: 1,
                    sample_rate: RATE,
                },
                channel_map: ChannelMap::mono(),
                source_index: Some(source),
                buffer_attr: BufferAttr {
                    max_length: u32::MAX,
                    fragment_size: piece,
                    ..BufferAttr::default()
                },
                flags: StreamFlags {
                    // If the device goes, the stream has to end, so that the meeting can say so.
                    no_move: true,
                    adjust_latency: true,
                    ..StreamFlags::default()
                },
                props: Props::new(),
                ..RecordStreamParams::default()
            }))?;
        ensure!(
            stream.sample_spec.format == SampleFormat::Float32Le,
            "the sound has an unknown format"
        );
        let (mut socket, version) = pulse.into_parts()?;
        let recording = Self(socket.get_ref().try_clone()?);
        thread::Builder::new()
            .name("meeting input".to_owned())
            .spawn(move || {
                let mut clock = Clock::default();
                // An error is the end of the stream. The meeting notices that no more sound comes.
                while let Ok(samples) = read(&mut socket, version) {
                    if !samples.is_empty() {
                        sink.hear(clock.place(HostTime::now(), samples.len()), samples);
                    }
                }
            })?;
        Ok(recording)
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

/// The next piece of sound. Empty for a message that is none.
fn read(socket: &mut std::io::BufReader<UnixStream>, version: u16) -> Result<Vec<f32>> {
    const COMMAND: u32 = u32::MAX;
    let mut head = [0; protocol::DESCRIPTOR_SIZE];
    socket.read_exact(&mut head)?;
    let about = protocol::read_descriptor(&mut &head[..])?;
    let length = about.length as usize;
    ensure!(
        length <= protocol::MAX_MEMBLOCKQ_LENGTH,
        "a piece of sound is too long"
    );
    let mut body = vec![0; length];
    socket.read_exact(&mut body)?;
    if about.channel != COMMAND {
        let (samples, _) = body.as_chunks();
        return Ok(samples.iter().copied().map(f32::from_le_bytes).collect());
    }
    let message = [&head[..], &body].concat();
    match protocol::read_command_message(&mut &message[..], version)?.1 {
        Command::RecordStreamKilled(_) => bail!("the input is gone"),
        _ => Ok(Vec::new()),
    }
}

/// Tells when each piece was heard. They arrive in step with the device, but a busy computer hands them
/// over late, and then several at once. Counting the samples evens that out. The clock of a device can run
/// a little faster or slower than that of the computer, so the count slowly follows the arrivals.
#[derive(Default)]
struct Clock {
    /// The end of the last piece, in nanoseconds of [`HostTime`].
    end: Option<f64>,
}

impl Clock {
    /// Further off than this, sound is missing, and the count starts again.
    const LOST: f64 = 200e6;
    /// The part of the difference that one piece makes up for, so it takes about two seconds.
    const PACE: f64 = 0.01;

    /// When the first of these samples was heard, if the last one arrived just now.
    fn place(&mut self, now: HostTime, samples: usize) -> HostTime {
        let length = samples as f64 * 1e9 / f64::from(RATE);
        let now = now.0 as f64;
        let end = match self.end {
            Some(end) if (now - end - length).abs() < Self::LOST => {
                let counted = end + length;
                counted + (now - counted) * Self::PACE
            }
            _ => now,
        };
        self.end = Some(end);
        HostTime((end - length).max(0.0) as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meeting::JITTER;

    const PIECE: usize = RATE as usize / 50;
    /// Of a piece, in nanoseconds.
    const LENGTH: u64 = 20_000_000;

    /// The starts of pieces that arrive at these times.
    fn place(arrivals: impl Iterator<Item = u64>) -> Vec<u64> {
        let mut clock = Clock::default();
        arrivals
            .map(|at| clock.place(HostTime(1_000_000_000 + at), PIECE).0 - 1_000_000_000 + LENGTH)
            .collect()
    }

    /// The largest distance between the end of a piece and the start of the next one.
    fn largest_gap(starts: &[u64]) -> Duration {
        let gaps = starts
            .windows(2)
            .map(|two| (two[0] + LENGTH).abs_diff(two[1]));
        Duration::from_nanos(gaps.max().unwrap())
    }

    #[test]
    fn late_pieces_leave_no_gap() {
        // Every tenth comes 60 ms late, and those after it at once.
        let late = |piece: u64| 60_000_000_u64.saturating_sub(piece % 10 * LENGTH);
        let starts = place((1..1000).map(|piece| piece * LENGTH + late(piece)));
        assert!(largest_gap(&starts) < JITTER);
    }

    #[test]
    fn the_count_follows_a_device_that_runs_slower() {
        // By 200 in a million, more than any real one.
        let arrival = |piece: u64| piece * (LENGTH + LENGTH / 5000);
        // Ten minutes.
        let starts = place((1..30_000).map(arrival));
        assert!(largest_gap(&starts) < JITTER);
        let off = starts.last().unwrap().abs_diff(arrival(29_999));
        assert!(Duration::from_nanos(off) < JITTER, "{off} ns off");
    }

    #[test]
    fn a_real_gap_stays_one() {
        let starts = place([20_000_000, 40_000_000, 560_000_000].into_iter());
        assert_eq!(largest_gap(&starts), Duration::from_millis(500));
    }
}
