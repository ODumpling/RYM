use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use cpal::ErrorKind;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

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
        let mono: Vec<f32> = samples
            .chunks_exact(channels.into())
            .map(|frame| frame.iter().sum::<f32>() / f32::from(channels))
            .collect();
        if rate == Self::RATE || mono.is_empty() {
            return Ok(Self(mono));
        }
        let mut resampler = Fft::<f32>::new(
            rate as usize,
            Self::RATE as usize,
            1024,
            1,
            FixedSync::Input,
        )?;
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

/// One open take. Dropping it discards the audio and releases the input.
pub trait Recording {
    /// Stays silent for an input that has no live sound.
    fn level(&self) -> Level {
        Level::default()
    }

    fn finish(self: Box<Self>) -> Result<Clip>;
}

/// The default input device. Call [`ensure_microphone_access`] first.
///
/// Building a stream takes about as long as starting the hardware, so a built stream waits between
/// takes. macOS runs the microphone, and shows its indicator, only while a take is open.
pub struct Microphone {
    host: cpal::Host,
    ready: Ready,
}

type Ready = Arc<Mutex<Option<Input>>>;

impl Microphone {
    pub fn new(host: cpal::Host) -> Self {
        // Without a device now, the first take looks again and reports what is wrong.
        let input = default_input(&host).and_then(|(device, config)| Input::build(device, config));
        Self {
            host,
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
        let (device, config) = default_input(&self.host)?;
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

/// Every take yields the same clip.
impl Source for Clip {
    fn open(&mut self) -> Result<Box<dyn Recording>> {
        Ok(Box::new(self.clone()))
    }
}

impl Recording for Clip {
    fn finish(self: Box<Self>) -> Result<Clip> {
        Ok(*self)
    }
}

fn default_input(host: &cpal::Host) -> Result<(cpal::Device, cpal::StreamConfig)> {
    let device = host
        .default_input_device()
        .ok_or_else(|| anyhow!("no audio input device; connect or enable a microphone"))?;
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

#[derive(Default)]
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
