use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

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

/// One open take. Dropping it discards the audio and releases the input.
pub trait Recording {
    fn finish(self: Box<Self>) -> Result<Clip>;
}

/// The default input device. Call [`ensure_microphone_access`] first.
pub struct Microphone {
    host: cpal::Host,
}

impl Microphone {
    pub fn new(host: cpal::Host) -> Self {
        Self { host }
    }
}

impl Default for Microphone {
    fn default() -> Self {
        Self::new(cpal::default_host())
    }
}

impl Source for Microphone {
    fn open(&mut self) -> Result<Box<dyn Recording>> {
        Ok(Box::new(Recorder::start(&self.host)?))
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

#[derive(Default)]
struct Capture {
    samples: Vec<f32>,
    error: Option<cpal::Error>,
}

struct Recorder {
    stream: cpal::Stream,
    config: cpal::StreamConfig,
    capture: Arc<Mutex<Capture>>,
}

impl Recorder {
    fn start(host: &cpal::Host) -> Result<Self> {
        let device = host
            .default_input_device()
            .ok_or_else(|| anyhow!("no audio input device; connect or enable a microphone"))?;
        let config = device
            .default_input_config()
            .context("cannot read the input device's format")?
            .config();
        let capture = Arc::new(Mutex::new(Capture::default()));
        let (on_data, on_error) = (capture.clone(), capture.clone());
        let stream = device
            .build_input_stream(
                config,
                move |data: &[f32], _| on_data.lock().unwrap().samples.extend_from_slice(data),
                move |error| match error.kind() {
                    ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied => {
                        eprintln!("audio: {error}")
                    }
                    _ => on_error.lock().unwrap().error = Some(error),
                },
                None,
            )
            .context("cannot open the microphone")?;
        stream.play().context("cannot start the microphone")?;
        Ok(Self {
            stream,
            config,
            capture,
        })
    }
}

impl Recording for Recorder {
    fn finish(self: Box<Self>) -> Result<Clip> {
        drop(self.stream);
        let capture = std::mem::take(&mut *self.capture.lock().unwrap());
        if let Some(error) = capture.error {
            return Err(error).context("microphone: recording failed");
        }
        Clip::from_interleaved(
            &capture.samples,
            self.config.channels,
            self.config.sample_rate,
        )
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
