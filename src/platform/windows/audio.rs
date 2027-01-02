//! Access to the microphone, the inputs to choose from, and the mute of the output.

use std::sync::mpsc::{Sender, channel};
use std::thread;

use anyhow::{Context, Result, bail};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    DEVICE_STATE, EDataFlow, ERole, IMMDevice, IMMNotificationClient, IMMNotificationClient_Impl,
    eCapture, eConsole, eRender,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::core::{PCWSTR, implement, w};

use super::endpoints;
use crate::audio::InputDevice;

/// How much sound comes at a time. Windows picks about 10 ms.
pub fn buffer_size(_: &cpal::Device, _: u32) -> cpal::BufferSize {
    cpal::BufferSize::Default
}

/// Windows does not ask about a program like this one. One setting is for all of them.
pub fn ensure_microphone_access() -> Result<()> {
    const ALL: PCWSTR = w!(
        r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone"
    );
    const PROGRAMS: PCWSTR = w!(
        r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone\NonPackaged"
    );
    let settings = [
        (HKEY_LOCAL_MACHINE, ALL),
        (HKEY_CURRENT_USER, ALL),
        (HKEY_CURRENT_USER, PROGRAMS),
    ];
    if settings.into_iter().any(|(root, key)| is_denied(root, key)) {
        bail!(
            "microphone access is denied; turn on \"Microphone access\" and \"Let desktop apps access \
             your microphone\" in Settings > Privacy & security > Microphone"
        );
    }
    Ok(())
}

/// Without the setting, nobody has changed it.
fn is_denied(root: HKEY, key: PCWSTR) -> bool {
    let mut value = [0_u16; 16];
    let mut size = size_of_val(&value) as u32;
    let data = value.as_mut_ptr().cast();
    // SAFETY: the size is that of `value`.
    let read = unsafe {
        let name = w!("Value");
        RegGetValueW(
            root,
            key,
            name,
            RRF_RT_REG_SZ,
            None,
            Some(data),
            Some(&mut size),
        )
    };
    let value = value.split(|unit| *unit == 0).next().unwrap_or_default();
    read.is_ok() && String::from_utf16_lossy(value) == "Deny"
}

/// The connected inputs. This starts none of them.
pub fn inputs() -> Vec<InputDevice> {
    let devices = endpoints::connected(eCapture).unwrap_or_default();
    devices.iter().filter_map(input).collect()
}

pub fn default_input_name() -> Option<String> {
    endpoints::name(&endpoints::default(eCapture).ok()?).ok()
}

fn input(device: &IMMDevice) -> Option<InputDevice> {
    Some(InputDevice {
        id: endpoints::id(device).ok()?,
        name: endpoints::name(device).ok()?,
    })
}

/// Calls back on any thread when an input comes or goes, or another one is the default.
pub fn watch_inputs(changed: impl Fn() + Send + Sync + 'static) -> Result<()> {
    let (sender, changes) = channel();
    let all = endpoints::all()?;
    let watcher: IMMNotificationClient = Changes(sender).into();
    // SAFETY: Windows keeps the watcher. Nothing takes it away again.
    unsafe { all.RegisterEndpointNotificationCallback(&watcher)? };
    // It works for as long as this exists.
    std::mem::forget(all);
    thread::Builder::new()
        .name("inputs".to_owned())
        .spawn(move || {
            while changes.recv().is_ok() {
                // One device says several things at once.
                changes.try_iter().for_each(drop);
                changed();
            }
        })?;
    Ok(())
}

/// Tells another thread, because Windows waits for these calls.
#[implement(IMMNotificationClient)]
struct Changes(Sender<()>);

impl Changes {
    fn tell(&self) -> windows::core::Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

#[allow(non_snake_case)]
impl IMMNotificationClient_Impl for Changes_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> windows::core::Result<()> {
        self.tell()
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> windows::core::Result<()> {
        self.tell()
    }

    fn OnDeviceRemoved(&self, _: &PCWSTR) -> windows::core::Result<()> {
        self.tell()
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        if flow == eCapture && role == eConsole {
            self.tell()?;
        }
        Ok(())
    }

    /// Such as the volume.
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> windows::core::Result<()> {
        Ok(())
    }
}

/// The ID of the output that [`mute_output`] muted. Dropping it lets the sound go on.
pub struct Muted(String);

/// Mutes the default output, or returns `None` if the user already has.
pub fn mute_output() -> Result<Option<Muted>> {
    let output = endpoints::default(eRender).context("nothing can play sound")?;
    let volume: IAudioEndpointVolume = endpoints::activate(&output)?;
    // SAFETY: plain calls. Nobody has to know who it was.
    unsafe {
        if volume.GetMute()?.as_bool() {
            return Ok(None);
        }
        let muted = Muted(endpoints::id(&output)?);
        volume.SetMute(true, std::ptr::null())?;
        Ok(Some(muted))
    }
}

impl Drop for Muted {
    fn drop(&mut self) {
        // Looks for it again, because Windows forgets what was open when it restarts its sound. An output
        // that is gone has nothing to unmute.
        let Some(output) = endpoints::by_id(&self.0) else {
            return;
        };
        let volume = endpoints::activate::<IAudioEndpointVolume>(&output);
        // SAFETY: as above.
        let _ = volume.and_then(|volume| unsafe { volume.SetMute(false, std::ptr::null()) });
    }
}
