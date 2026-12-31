//! The real audio host, with a record of when each stream was built, started and first heard from.
//! `Microphone` runs on it unchanged, so the times belong to the code that ships.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    Data, DeviceDescription, DeviceId, Error, FrameCount, InputCallbackInfo, OutputCallbackInfo,
    SampleFormat, StreamConfig, StreamInstant, SupportedStreamConfig,
};
use rym::audio::Clip;

#[derive(Clone, Debug, Default)]
pub struct Log(Arc<Mutex<Times>>);

#[derive(Clone, Debug, Default)]
pub struct Times {
    /// How long each stream took to build.
    pub builds: Vec<Duration>,
    /// How long the last start took.
    pub start: Duration,
    /// When the last start began, on both clocks.
    clocks: Option<(Instant, StreamInstant)>,
    pub buffers: Vec<Buffer>,
    pub rate: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Buffer {
    pub frames: usize,
    /// When the app received it.
    pub arrived: Instant,
    /// When the microphone heard its first frame.
    pub heard: Instant,
}

impl Times {
    /// The buffer that the clip starts in, and when the microphone heard the start of the clip.
    pub fn first_kept(&self, clip: &Clip) -> Option<(Buffer, Instant)> {
        let frames: usize = self.buffers.iter().map(|buffer| buffer.frames).sum();
        let kept = clip.seconds() * self.rate as f32;
        let mut dropped = frames.saturating_sub(kept.round() as usize);
        for buffer in &self.buffers {
            if dropped < buffer.frames {
                let into = Duration::from_secs_f32(dropped as f32 / self.rate as f32);
                return Some((*buffer, buffer.heard + into));
            }
            dropped -= buffer.frames;
        }
        None
    }
}

impl Log {
    pub fn host(&self) -> cpal::Host {
        cpal::platform::CustomHost::from_host(TimedHost(self.clone())).into()
    }

    /// The times since the last call.
    pub fn take(&self) -> Times {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

struct TimedHost(Log);

#[derive(Clone, Debug)]
pub struct TimedDevice(cpal::Device, Log);

impl PartialEq for TimedDevice {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl Eq for TimedDevice {}

impl std::hash::Hash for TimedDevice {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

pub struct TimedStream(cpal::Stream, Log);

impl HostTrait for TimedHost {
    type Devices = std::iter::Empty<TimedDevice>;
    type Device = TimedDevice;

    fn is_available() -> bool {
        true
    }

    fn devices(&self) -> Result<Self::Devices, Error> {
        Ok(std::iter::empty())
    }

    fn default_input_device(&self) -> Option<TimedDevice> {
        let device = cpal::default_host().default_input_device()?;
        Some(TimedDevice(device, self.0.clone()))
    }

    fn default_output_device(&self) -> Option<TimedDevice> {
        None
    }
}

impl DeviceTrait for TimedDevice {
    type SupportedInputConfigs = cpal::SupportedInputConfigs;
    type SupportedOutputConfigs = cpal::SupportedOutputConfigs;
    type Stream = TimedStream;

    fn description(&self) -> Result<DeviceDescription, Error> {
        self.0.description()
    }

    fn id(&self) -> Result<DeviceId, Error> {
        self.0.id()
    }

    fn supported_input_configs(&self) -> Result<Self::SupportedInputConfigs, Error> {
        self.0.supported_input_configs()
    }

    fn supported_output_configs(&self) -> Result<Self::SupportedOutputConfigs, Error> {
        self.0.supported_output_configs()
    }

    fn default_input_config(&self) -> Result<SupportedStreamConfig, Error> {
        self.0.default_input_config()
    }

    fn default_output_config(&self) -> Result<SupportedStreamConfig, Error> {
        self.0.default_output_config()
    }

    fn build_input_stream_raw<D, E>(
        &self,
        config: StreamConfig,
        format: SampleFormat,
        mut on_data: D,
        on_error: E,
        timeout: Option<Duration>,
    ) -> Result<TimedStream, Error>
    where
        D: FnMut(&Data, &InputCallbackInfo) + Send + 'static,
        E: FnMut(Error) + Send + 'static,
    {
        let log = self.1.clone();
        let on_timed_data = move |data: &Data, info: &InputCallbackInfo| {
            let arrived = Instant::now();
            on_data(data, info);
            let mut times = log.0.lock().unwrap();
            times.rate = config.sample_rate;
            if let Some((instant, stream)) = times.clocks {
                let heard = info.timestamp().capture;
                let heard = match heard.checked_duration_since(stream) {
                    Some(after) => instant + after,
                    None => instant - stream.duration_since(heard),
                };
                times.buffers.push(Buffer {
                    frames: data.len() / usize::from(config.channels),
                    arrived,
                    heard,
                });
            }
        };
        let began = Instant::now();
        let stream =
            self.0
                .build_input_stream_raw(config, format, on_timed_data, on_error, timeout)?;
        self.1.0.lock().unwrap().builds.push(began.elapsed());
        Ok(TimedStream(stream, self.1.clone()))
    }

    fn build_output_stream_raw<D, E>(
        &self,
        _: StreamConfig,
        _: SampleFormat,
        _: D,
        _: E,
        _: Option<Duration>,
    ) -> Result<TimedStream, Error>
    where
        D: FnMut(&mut Data, &OutputCallbackInfo) + Send + 'static,
        E: FnMut(Error) + Send + 'static,
    {
        unreachable!("the microphone has no output")
    }
}

impl std::fmt::Display for TimedDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl StreamTrait for TimedStream {
    fn play(&self) -> Result<(), Error> {
        let began = Instant::now();
        self.1.0.lock().unwrap().clocks = Some((began, self.0.now()));
        let played = self.0.play();
        self.1.0.lock().unwrap().start = began.elapsed();
        played
    }

    fn pause(&self) -> Result<(), Error> {
        self.0.pause()
    }

    fn now(&self) -> StreamInstant {
        self.0.now()
    }

    fn buffer_size(&self) -> Result<FrameCount, Error> {
        self.0.buffer_size()
    }
}
