//! Access to the microphone, and the inputs to choose from.

use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};

pub use super::core_audio::{default_input_name, inputs, mute_output, watch_inputs};

/// How much sound comes at a time. Core Audio picks about 11 ms.
pub fn buffer_size(_: &cpal::Device, _: u32) -> cpal::BufferSize {
    cpal::BufferSize::Default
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
