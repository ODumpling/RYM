use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Weak, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
pub use cpal::default_host;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{DeviceId, ErrorKind};
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

pub use crate::meeting::core_audio::{
    InputDevice, default_input_name, inputs, mute_output, watch_inputs,
};

/// Mono samples at [`Clip::RATE`].
#[derive(Clone, Debug)]
pub struct Clip(Vec<f32>);

impl Clip {
    pub const RATE: u32 = 16_000;

    pub fn from_wav(path: &Path) -> Result<Self> {
        let mut reader = hound::WavReader::open(path)
            .with_context(|| format!("cannot open {}", path.display()))?;
        let spec = reader.spec();
        let samples: Result<Vec<f32>, _> = match spec.sample_format {
            hound::SampleFormat::Float => reader.samples::<f32>().collect(),
            hound::SampleFormat::Int => {
                let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
                reader
                    .samples::<i32>()
                    .map(|s| s.map(|s| s as f32 * scale))
                    .collect()
            }
        };
        let samples = samples.with_context(|| format!("cannot decode {}", path.display()))?;
        Self::from_interleaved(&samples, spec.channels, spec.sample_rate)
    }

    pub fn from_interleaved(samples: &[f32], channels: u16, rate: u32) -> Result<Self> {
        let mono = mono(samples, channels);
        if rate == Self::RATE || mono.is_empty() {
            return Ok(Self(mono));
        }
        let mut resampler = resampler(rate)?;
        let input = InterleavedSlice::new(&mono, 1, mono.len())?;
        Ok(Self(
            resampler.process_all(&input, mono.len(), None)?.take_data(),
        ))
    }

    pub fn samples(&self) -> &[f32] {
        &self.0
    }

    pub fn seconds(&self) -> f32 {
        self.0.len() as f32 / Self::RATE as f32
    }
}

fn mono(samples: &[f32], channels: u16) -> Vec<f32> {
    samples
        .chunks_exact(channels.into())
        .map(|frame| frame.iter().sum::<f32>() / f32::from(channels))
        .collect()
}

/// Where takes record from.
pub trait Source: Send {
    fn open(&mut self) -> Result<Box<dyn Recording>>;
}

/// How loud a take is while it records. Every clone reads the same take.
#[derive(Clone, Debug, Default)]
pub struct Level(Arc<AtomicU32>);

impl Level {
    /// The loudest sample since the last call, where 1.0 is full scale, or 0.0 without new audio.
    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.0.swap(0, Ordering::Relaxed))
    }

    fn hear(&self, samples: &[f32]) {
        let peak = samples.iter().fold(0.0, |peak: f32, s| peak.max(s.abs()));
        // The bits of positive floats sort like the floats.
        self.0.fetch_max(peak.to_bits(), Ordering::Relaxed);
    }
}

/// The audio of a take while it records. It does not keep the audio or the input after the take.
#[derive(Clone, Debug, Default)]
pub struct Sound(Playing);

#[derive(Clone, Debug, Default)]
enum Playing {
    #[default]
    Nothing,
    Microphone {
        capture: Arc<Mutex<Capture>>,
        /// Tells this take from the next one of the same input.
        level: Level,
        config: cpal::StreamConfig,
    },
    /// Plays from `since` on.
    Clip { clip: Weak<Clip>, since: Instant },
}

impl Sound {
    pub fn listen(&self) -> Result<Listener> {
        let (heard, converter) = match &self.0 {
            Playing::Microphone { config, .. } => (
                stale_samples(config),
                Converter::new(config.channels, config.sample_rate)?,
            ),
            _ => (0, Converter::new(1, Clip::RATE)?),
        };
        Ok(Listener {
            sound: self.clone(),
            heard,
            converter,
        })
    }

    pub fn has_ended(&self) -> bool {
        self.since(0, 0).is_none()
    }

    /// At most `most` seconds of the samples of the input from number `heard` on, or `None` after the
    /// take.
    fn since(&self, heard: usize, most: usize) -> Option<Vec<f32>> {
        let part = |samples: &[f32], rate: usize| {
            let rest = samples.get(heard..).unwrap_or_default();
            rest[..rest.len().min(most * rate)].to_vec()
        };
        match &self.0 {
            Playing::Nothing => None,
            Playing::Microphone {
                capture,
                level,
                config,
            } => {
                let capture = capture.lock().unwrap();
                let samples = capture.take.as_ref()?;
                let second = config.sample_rate as usize * usize::from(config.channels);
                Arc::ptr_eq(&capture.level.0, &level.0).then(|| part(samples, second))
            }
            Playing::Clip { clip, since } => {
                let clip = clip.upgrade()?;
                let played = (since.elapsed().as_secs_f64() * f64::from(Clip::RATE)) as usize;
                let samples = clip.samples();
                let samples = &samples[..played.min(samples.len())];
                Some(part(samples, Clip::RATE as usize))
            }
        }
    }
}

/// Reads the audio of a take from its start.
pub struct Listener {
    sound: Sound,
    /// The number of samples of the input that were read.
    heard: usize,
    converter: Converter,
}

impl Listener {
    /// The mono samples at [`Clip::RATE`] that came since the last call, or `None` after the take. It
    /// returns about a second at most, so a slow reader has to call it until nothing is left.
    pub fn hear(&mut self) -> Result<Option<Vec<f32>>> {
        let Some(new) = self.sound.since(self.heard, 1) else {
            return Ok(None);
        };
        self.heard += new.len();
        self.converter.convert(&new).map(Some)
    }
}

/// Converts audio that comes in pieces, so that the pieces fit together without a click.
struct Converter {
    channels: u16,
    /// `None` if the rate is right.
    resampler: Option<Fft<f32>>,
    /// Too short for the resampler.
    rest: Vec<f32>,
    /// The samples that the resampler adds at the start.
    delay: usize,
}

impl Converter {
    fn new(channels: u16, rate: u32) -> Result<Self> {
        let resampler = match rate {
            Clip::RATE => None,
            _ => Some(resampler(rate)?),
        };
        Ok(Self {
            channels,
            rest: Vec::new(),
            delay: resampler.as_ref().map_or(0, Resampler::output_delay),
            resampler,
        })
    }

    fn convert(&mut self, samples: &[f32]) -> Result<Vec<f32>> {
        self.rest.extend(mono(samples, self.channels));
        let Some(resampler) = &mut self.resampler else {
            return Ok(std::mem::take(&mut self.rest));
        };
        let mut converted = Vec::new();
        while self.rest.len() >= resampler.input_frames_next() {
            let next = resampler.input_frames_next();
            let input = InterleavedSlice::new(&self.rest, 1, next)?;
            converted.extend(resampler.process(&input, None)?.take_data());
            self.rest.drain(..next);
        }
        let late = self.delay.min(converted.len());
        self.delay -= late;
        Ok(converted.split_off(late))
    }
}

fn resampler(rate: u32) -> Result<Fft<f32>> {
    let (from, to) = (rate as usize, Clip::RATE as usize);
    Ok(Fft::new(from, to, 1024, 1, FixedSync::Input)?)
}

/// One open take. Dropping it discards the audio and releases the input.
pub trait Recording {
    /// Stays silent for an input that has no live sound.
    fn level(&self) -> Level {
        Level::default()
    }

    /// Ends at once for an input that has no live sound.
    fn sound(&self) -> Sound {
        Sound::default()
    }

    fn finish(self: Box<Self>) -> Result<Clip>;
}

/// The chosen input device, or else the default one. Call [`ensure_microphone_access`] first.
///
/// Building a stream takes about as long as starting the hardware, so a built stream waits between
/// takes. macOS runs the microphone, and shows its indicator, only while a take is open.
pub struct Microphone {
    host: cpal::Host,
    chosen: Box<dyn Fn() -> Option<String> + Send>,
    ready: Ready,
}

type Ready = Arc<Mutex<Option<Input>>>;

impl Microphone {
    pub fn new(host: cpal::Host) -> Self {
        Self::choosing(host, || None)
    }

    /// `chosen` returns the ID of an [`InputDevice`]. Each take asks for it, and records the default
    /// input while the chosen one is not connected.
    pub fn choosing(
        host: cpal::Host,
        chosen: impl Fn() -> Option<String> + Send + 'static,
    ) -> Self {
        // Without a device now, the first take looks again and reports what is wrong.
        let input =
            input(&host, chosen()).and_then(|(device, config)| Input::build(device, config));
        Self {
            host,
            chosen: Box::new(chosen),
            ready: Arc::new(Mutex::new(input.ok())),
        }
    }
}

impl Default for Microphone {
    fn default() -> Self {
        Self::new(cpal::default_host())
    }
}

impl Source for Microphone {
    fn open(&mut self) -> Result<Box<dyn Recording>> {
        let (device, config) = input(&self.host, (self.chosen)())?;
        let ready = self.ready.lock().unwrap().take();
        let started = ready
            .filter(|input| input.fits(&device, config))
            .filter(|input| input.start().is_ok());
        let input = match started {
            Some(input) => input,
            None => {
                let input = Input::build(device, config)?;
                input.start()?;
                input
            }
        };
        Ok(Box::new(Take {
            input: Some(input),
            ready: self.ready.clone(),
        }))
    }
}

/// Every take yields the same clip, however long it is. Its live sound plays in real time.
impl Source for Clip {
    fn open(&mut self) -> Result<Box<dyn Recording>> {
        Ok(Box::new(Playback {
            clip: Arc::new(self.clone()),
            since: Instant::now(),
        }))
    }
}

struct Playback {
    clip: Arc<Clip>,
    since: Instant,
}

impl Recording for Playback {
    fn sound(&self) -> Sound {
        Sound(Playing::Clip {
            clip: Arc::downgrade(&self.clip),
            since: self.since,
        })
    }

    fn finish(self: Box<Self>) -> Result<Clip> {
        Ok(Arc::unwrap_or_clone(self.clip))
    }
}

fn input(host: &cpal::Host, chosen: Option<String>) -> Result<(cpal::Device, cpal::StreamConfig)> {
    let chosen = chosen.and_then(|id| host.device_by_id(&DeviceId::new(host.id(), id)));
    // It has no format if it is disconnected just now.
    if let Some(Ok(input)) = chosen.map(with_format) {
        return Ok(input);
    }
    let device = host
        .default_input_device()
        .ok_or_else(|| anyhow!("no audio input device; connect or enable a microphone"))?;
    with_format(device)
}

fn with_format(device: cpal::Device) -> Result<(cpal::Device, cpal::StreamConfig)> {
    let config = device
        .default_input_config()
        .context("cannot read the input device's format")?
        .config();
    Ok((device, config))
}

/// Each start of the built-in microphone first delivers this much sound from when it last ran, which
/// is the end of an earlier take or another app's recording.
const STALE_FRAMES: usize = 512;

fn stale_samples(config: &cpal::StreamConfig) -> usize {
    STALE_FRAMES * usize::from(config.channels)
}

/// Buffers come every 11 ms or so. After this long without one, the input has stopped.
const STALLED: Duration = Duration::from_millis(250);

/// A stream that is silent until started. After an error it is of no more use.
struct Input {
    device: cpal::Device,
    config: cpal::StreamConfig,
    stream: cpal::Stream,
    capture: Arc<Mutex<Capture>>,
}

#[derive(Debug, Default)]
struct Capture {
    /// The samples of the open take. Audio that arrives without one is dropped.
    take: Option<Vec<f32>>,
    level: Level,
    last_heard: Option<Instant>,
    error: Option<cpal::Error>,
}

impl Input {
    fn build(device: cpal::Device, config: cpal::StreamConfig) -> Result<Self> {
        let capture = Arc::new(Mutex::new(Capture::default()));
        let (on_data, on_error) = (capture.clone(), capture.clone());
        let stale = stale_samples(&config);
        let stream = device
            .build_input_stream(
                config,
                move |data: &[f32], _| {
                    let capture = &mut *on_data.lock().unwrap();
                    if let Some(samples) = &mut capture.take {
                        if samples.len() >= stale {
                            capture.level.hear(data);
                        }
                        samples.extend_from_slice(data);
                        capture.last_heard = Some(Instant::now());
                    }
                },
                move |error| match error.kind() {
                    ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied => {
                        eprintln!("audio: {error}")
                    }
                    _ => on_error.lock().unwrap().error = Some(error),
                },
                None,
            )
            .context("cannot open the microphone")?;
        Ok(Self {
            device,
            config,
            stream,
            capture,
        })
    }

    fn fits(&self, device: &cpal::Device, config: cpal::StreamConfig) -> bool {
        self.device == *device
            && self.config == config
            && self.capture.lock().unwrap().error.is_none()
    }

    fn start(&self) -> Result<()> {
        self.capture.lock().unwrap().take = Some(Vec::new());
        self.stream.play().context("cannot start the microphone")
    }

    /// Releases the microphone, keeps the stream for the next take if it still works, and returns
    /// what this take recorded.
    fn stop(self, ready: &Ready) -> Result<Vec<f32>> {
        let stopped = Instant::now();
        // Core Audio waits here for the last callback, which needs the lock on `capture`.
        let paused = self.stream.pause();
        let capture = std::mem::take(&mut *self.capture.lock().unwrap());
        if let Some(error) = capture.error {
            return Err(error).context("microphone: recording failed");
        }
        // A lost input goes quiet at once, but the error can come seconds later.
        if let Some(last) = capture.last_heard
            && stopped.saturating_duration_since(last) > STALLED
        {
            bail!("the microphone stopped during the take; try again");
        }
        let now = self.device.default_input_config();
        if now.context("the microphone was disconnected")?.config() != self.config {
            bail!("the microphone changed its format; try again");
        }
        // Dropping a stream that did not pause closes it.
        if paused.is_ok() {
            *ready.lock().unwrap() = Some(self);
        }
        Ok(capture.take.unwrap_or_default())
    }
}

struct Take {
    /// Present until the take ends.
    input: Option<Input>,
    ready: Ready,
}

impl Recording for Take {
    fn level(&self) -> Level {
        let input = self.input.as_ref();
        input.map_or_else(Level::default, |input| {
            input.capture.lock().unwrap().level.clone()
        })
    }

    fn sound(&self) -> Sound {
        let input = self.input.as_ref();
        input.map_or_else(Sound::default, |input| {
            Sound(Playing::Microphone {
                capture: input.capture.clone(),
                level: self.level(),
                config: input.config,
            })
        })
    }

    fn finish(mut self: Box<Self>) -> Result<Clip> {
        let input = self.input.take().context("the take has ended")?;
        let config = input.config;
        let samples = input.stop(&self.ready)?;
        let stale = stale_samples(&config);
        if samples.len() <= stale {
            *self.ready.lock().unwrap() = None;
            bail!("the microphone sent no audio; try again");
        }
        Clip::from_interleaved(&samples[stale..], config.channels, config.sample_rate)
    }
}

impl Drop for Take {
    fn drop(&mut self) {
        if let Some(input) = self.input.take() {
            let _ = input.stop(&self.ready);
        }
    }
}

/// Core Audio records silence, not an error, when access is missing, so ask up front.
pub fn ensure_microphone_access() -> Result<()> {
    let audio = unsafe { AVMediaTypeAudio }.context("AVFoundation is unavailable")?;
    let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio) };
    let granted = match status {
        AVAuthorizationStatus::Authorized => true,
        AVAuthorizationStatus::NotDetermined => {
            eprintln!("waiting for microphone permission");
            let (tx, rx) = mpsc::channel();
            let reply = block2::RcBlock::new(move |granted: objc2::runtime::Bool| {
                let _ = tx.send(granted.as_bool());
            });
            unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &reply) };
            rx.recv_timeout(Duration::from_secs(120))
                .context("no answer to the microphone prompt")?
        }
        _ => false,
    };
    if !granted {
        bail!(
            "microphone access is denied; allow the app that launched rym in \
             System Settings > Privacy & Security > Microphone, then restart it"
        );
    }
    Ok(())
}
