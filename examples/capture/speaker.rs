use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use cpal::StreamInstant;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rym::audio::Clip;

/// An output that runs all the time, so that the moment a sound leaves it is known in advance.
pub struct Speaker {
    stream: cpal::Stream,
    rate: u32,
    play: Sender<(Vec<f32>, usize)>,
    began: Receiver<StreamInstant>,
}

impl Speaker {
    pub fn new() -> Result<Self> {
        let device = cpal::default_host()
            .default_output_device()
            .context("no speakers")?;
        let config = device.default_output_config()?.config();
        let channels = usize::from(config.channels);
        let (play, sounds) = channel::<(Vec<f32>, usize)>();
        let (began_tx, began) = channel();
        let mut sound = Vec::new().into_iter();
        let stream = device.build_output_stream(
            config,
            move |out: &mut [f32], info: &cpal::OutputCallbackInfo| {
                if let Ok((samples, silence)) = sounds.try_recv() {
                    let mut padded = vec![0.0; silence];
                    padded.extend(samples);
                    sound = padded.into_iter();
                    let _ = began_tx.send(info.timestamp().playback);
                }
                for frame in out.chunks_mut(channels) {
                    frame.fill(sound.next().unwrap_or(0.0));
                }
            },
            |error| eprintln!("speakers: {error}"),
            None,
        )?;
        stream.play()?;
        sleep(Duration::from_millis(200));
        Ok(Self {
            stream,
            rate: config.sample_rate,
            play,
            began,
        })
    }

    /// Returns when the sound leaves the speakers, which is more than `lead` from now.
    pub fn play(&self, clip: &Clip, lead: Duration) -> Result<Instant> {
        let silence = lead + Duration::from_millis(100);
        let samples = upsample(clip.samples(), self.rate);
        let frames = silence.as_secs_f32() * self.rate as f32;
        self.play.send((samples, frames as usize))?;
        let playback = self.began.recv_timeout(Duration::from_secs(2))?;
        let (now, stream_now) = (Instant::now(), self.stream.now());
        Ok(now + playback.duration_since(stream_now) + silence)
    }
}

fn upsample(samples: &[f32], rate: u32) -> Vec<f32> {
    let step = Clip::RATE as f32 / rate as f32;
    let at = |i: usize| samples.get(i).copied().unwrap_or(0.0);
    (0..(samples.len() as f32 / step) as usize)
        .map(|i| {
            let position = i as f32 * step;
            let before = position as usize;
            let part = position - before as f32;
            at(before) * (1.0 - part) + at(before + 1) * part
        })
        .collect()
}
