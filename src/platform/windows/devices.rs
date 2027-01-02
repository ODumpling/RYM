//! The inputs of a meeting on real hardware, from WASAPI.
//!
//! What all apps play comes from the output itself, which Windows calls loopback.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::slice;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{Context, Result};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AudioSessionStateActive, IAudioCaptureClient,
    IAudioClient, IAudioRenderClient, IAudioSessionControl2, IAudioSessionManager2, IMMDevice,
    WAVEFORMATEX, eCapture, eRender,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::core::Interface;

use super::{endpoints, nanos, target};
use crate::meeting::{AudioUser, HostTime, Inputs, Opened, Sink, Track};

/// Windows turns the sound of every device into this. Most have it already.
const RATE: u32 = 48_000;
/// How often to fetch the sound.
const PIECE: Duration = Duration::from_millis(10);
/// How much sound can wait for that on a busy computer.
const BUFFER: Duration = Duration::from_millis(500);

/// The microphone, and what the default output plays.
pub struct Devices {
    /// Returns the ID of an [`InputDevice`](crate::audio::InputDevice). The meeting changes over when this
    /// does. The default input stands in while that one is not connected.
    pub microphone: Box<dyn Fn() -> Option<String> + Send>,
}

impl Inputs for Devices {
    fn current(&mut self, track: Track) -> Option<u64> {
        let id = endpoints::id(&self.find(track).ok()?).ok()?;
        let mut number = DefaultHasher::new();
        id.hash(&mut number);
        Some(number.finish())
    }

    fn open(&mut self, track: Track, sink: Sink) -> Result<Opened> {
        let device = self.find(track)?;
        let name = match track {
            Track::Microphone => endpoints::name(&device)?,
            Track::System => "System audio".to_owned(),
        };
        let recording = Recording::start(endpoints::id(&device)?, track, sink)
            .with_context(|| format!("cannot start {name}"))?;
        Ok(Opened {
            name,
            rate: RATE,
            guard: Box::new(recording),
        })
    }

    fn is_playing(&mut self) -> bool {
        let output = endpoints::default(eRender);
        output.is_ok_and(|output| !users(&output).is_empty())
    }
}

impl Devices {
    fn find(&self, track: Track) -> Result<IMMDevice> {
        match track {
            Track::Microphone => (self.microphone)()
                .and_then(|id| endpoints::by_id(&id))
                .map_or_else(|| endpoints::default(eCapture), Ok)
                .context("no microphone; connect or enable one"),
            Track::System => endpoints::default(eRender).context("nothing can play sound"),
        }
    }
}

/// Hears nothing. Leaves out RYM itself.
pub fn audio_users() -> Vec<AudioUser> {
    let users = |input: bool| {
        let flow = if input { eCapture } else { eRender };
        let devices = endpoints::connected(flow).unwrap_or_default();
        let programs = devices.into_iter().flat_map(|device| users(&device));
        programs.filter_map(move |process| {
            Some(AudioUser {
                app: target::program(process)?,
                input,
                output: !input,
            })
        })
    };
    users(true).chain(users(false)).collect()
}

/// The other processes that use a device now. 0 is Windows itself.
fn users(device: &IMMDevice) -> Vec<u32> {
    // SAFETY: plain calls.
    let users = || unsafe {
        let sessions: IAudioSessionManager2 = endpoints::activate(device)?;
        let sessions = sessions.GetSessionEnumerator()?;
        let mut users = Vec::new();
        for index in 0..sessions.GetCount()? {
            let session = sessions.GetSession(index)?;
            if session.GetState()? == AudioSessionStateActive {
                users.push(session.cast::<IAudioSessionControl2>()?.GetProcessId()?);
            }
        }
        windows::core::Result::Ok(users)
    };
    let mut users = users().unwrap_or_default();
    users.retain(|process| *process != std::process::id());
    users
}

/// A stream with a thread of its own, until this is dropped.
struct Recording {
    /// The thread ends when this is closed.
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Recording {
    fn start(device: String, track: Track, sink: Sink) -> Result<Self> {
        let (stop, stopped) = channel();
        let (ready_tx, ready) = channel();
        let thread = thread::Builder::new()
            .name("meeting input".to_owned())
            .spawn(move || {
                let stream = match Stream::start(&device, track) {
                    Ok(stream) => stream,
                    Err(error) => return drop(ready_tx.send(Err(error))),
                };
                let _ = ready_tx.send(Ok(()));
                while stopped.recv_timeout(PIECE) == Err(RecvTimeoutError::Timeout) {
                    // An error is the end of the stream. The meeting notices that no more sound comes.
                    if stream.fetch(&sink).is_err() {
                        return;
                    }
                }
            })?;
        ready.recv().context("the thread of the input stopped")??;
        Ok(Self {
            stop: Some(stop),
            thread: Some(thread),
        })
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.stop = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Stream {
    capture: IAudioCaptureClient,
    /// Of the system audio only.
    silence: Option<Silence>,
    /// Keeps the stream open.
    _client: IAudioClient,
}

impl Stream {
    fn start(device: &str, track: Track) -> Result<Self> {
        let device = endpoints::by_id(device).context("it was disconnected")?;
        let (silence, flags) = match track {
            Track::Microphone => (None, 0),
            Track::System => (Some(Silence::start(&device)?), AUDCLNT_STREAMFLAGS_LOOPBACK),
        };
        let client = client(&device, flags)?;
        // SAFETY: the client is ready.
        unsafe {
            let capture = client.GetService()?;
            client.Start()?;
            Ok(Self {
                capture,
                silence,
                _client: client,
            })
        }
    }

    /// Hands over all sound that has come.
    fn fetch(&self, sink: &Sink) -> windows::core::Result<()> {
        if let Some(silence) = &self.silence {
            silence.go_on()?;
        }
        let has = |flags: u32, flag: i32| flags & flag.cast_unsigned() != 0;
        // SAFETY: the samples are there until `ReleaseBuffer`, and have the format of `client`.
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut count, mut flags, mut at) = (std::ptr::null_mut(), 0, 0, 0);
                self.capture
                    .GetBuffer(&mut data, &mut count, &mut flags, None, Some(&mut at))?;
                let samples = if has(flags, AUDCLNT_BUFFERFLAGS_SILENT.0) {
                    vec![0.0; count as usize]
                } else {
                    slice::from_raw_parts(data.cast::<f32>(), count as usize).to_vec()
                };
                self.capture.ReleaseBuffer(count)?;
                let age = if has(flags, AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0) {
                    i64::from(count) * 1_000_000_000 / i64::from(RATE)
                } else {
                    age(at)
                };
                sink.hear(HostTime(nanos().saturating_add_signed(-age)), samples);
            }
        }
        Ok(())
    }
}

/// The nanoseconds since `at` in the units of 100 ns in which Windows says when sound was heard. That
/// clock also runs while the computer sleeps, unlike [`nanos`].
fn age(at: u64) -> i64 {
    let (mut now, mut second) = (0, 0);
    // SAFETY: both pointers are valid, and these do not fail.
    unsafe {
        let _ = QueryPerformanceCounter(&mut now);
        let _ = QueryPerformanceFrequency(&mut second);
    }
    let now = i128::from(now) * 10_000_000 / i128::from(second.max(1));
    (now as i64 - at as i64) * 100
}

/// Plays nothing. Without a stream that plays, an output has no sound to hear, not even silence.
struct Silence {
    client: IAudioClient,
    render: IAudioRenderClient,
    size: u32,
}

impl Silence {
    fn start(output: &IMMDevice) -> windows::core::Result<Self> {
        let client = client(output, 0)?;
        // SAFETY: the client is ready.
        unsafe {
            let silence = Self {
                render: client.GetService()?,
                size: client.GetBufferSize()?,
                client,
            };
            silence.go_on()?;
            silence.client.Start()?;
            Ok(silence)
        }
    }

    fn go_on(&self) -> windows::core::Result<()> {
        // SAFETY: Windows does not read a buffer that is silent.
        unsafe {
            let free = self.size - self.client.GetCurrentPadding()?;
            if free > 0 {
                self.render.GetBuffer(free)?;
                let silent = AUDCLNT_BUFFERFLAGS_SILENT.0.cast_unsigned();
                self.render.ReleaseBuffer(free, silent)?;
            }
        }
        Ok(())
    }
}

/// A stream of mono samples at [`RATE`], which does not run yet.
fn client(device: &IMMDevice, flags: u32) -> windows::core::Result<IAudioClient> {
    const FLOAT: u16 = 3;
    const SAMPLE: u32 = size_of::<f32>() as u32;
    let format = WAVEFORMATEX {
        wFormatTag: FLOAT,
        nChannels: 1,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * SAMPLE,
        nBlockAlign: SAMPLE as u16,
        wBitsPerSample: SAMPLE as u16 * 8,
        cbSize: 0,
    };
    let convert = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    let buffer = (BUFFER.as_nanos() / 100) as i64;
    let client: IAudioClient = endpoints::activate(device)?;
    // SAFETY: the pointer is valid.
    unsafe {
        let shared = AUDCLNT_SHAREMODE_SHARED;
        client.Initialize(shared, flags | convert, buffer, 0, &format, None)?;
    }
    Ok(client)
}
