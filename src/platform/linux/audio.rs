//! The inputs to choose from. PulseAudio lists them, or PipeWire in its place, or else ALSA.

use std::thread;
use std::time::Duration;

use anyhow::Result;
use cpal::traits::{DeviceTrait, HostTrait};
use cpal::{BufferSize, HostId};

pub use super::pulse::mute_output;
use crate::audio::InputDevice;

/// Linux asks nobody. A sandbox that does, does so when RYM opens the microphone.
pub fn ensure_microphone_access() -> Result<()> {
    Ok(())
}

/// How much sound comes at a time, 10 ms. PulseAudio would collect two seconds otherwise. RYM would wait
/// for the first of them, and lose what it had of the last.
pub fn buffer_size(device: &cpal::Device, rate: u32) -> BufferSize {
    match device.id() {
        Ok(id) if id.host() == HostId::PulseAudio => BufferSize::Fixed(rate / 100),
        _ => BufferSize::Default,
    }
}

/// The connected inputs. This starts none of them. What a speaker plays is none.
pub fn inputs() -> Vec<InputDevice> {
    let devices = cpal::default_host().input_devices();
    devices.map_or_else(
        |_| Vec::new(),
        |devices| devices.filter_map(input).collect(),
    )
}

pub fn default_input_name() -> Option<String> {
    Some(input(cpal::default_host().default_input_device()?)?.name)
}

fn input(device: cpal::Device) -> Option<InputDevice> {
    let input = InputDevice {
        id: device.id().ok()?.id().to_owned(),
        name: device.description().ok()?.name().to_owned(),
    };
    // PulseAudio has a source with this name for every speaker.
    (!input.id.ends_with(".monitor")).then_some(input)
}

/// Calls back on any thread when an input comes or goes, or another one is the default.
pub fn watch_inputs(changed: impl Fn() + Send + Sync + 'static) -> Result<()> {
    const LOOK: Duration = Duration::from_secs(2);
    let look = || (inputs(), default_input_name());
    thread::Builder::new()
        .name("inputs".to_owned())
        .spawn(move || {
            let mut known = look();
            loop {
                thread::sleep(LOOK);
                let now = look();
                if now != known {
                    known = now;
                    changed();
                }
            }
        })?;
    Ok(())
}
