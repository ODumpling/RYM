//! The inputs and outputs for sound, which Windows calls endpoints.

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, EDataFlow, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eConsole,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::core::{HSTRING, Interface, Result};

pub fn all() -> Result<IMMDeviceEnumerator> {
    super::use_com()?;
    // SAFETY: COM can be used now.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

pub fn default(flow: EDataFlow) -> Result<IMMDevice> {
    // SAFETY: a plain call.
    unsafe { all()?.GetDefaultAudioEndpoint(flow, eConsole) }
}

pub fn connected(flow: EDataFlow) -> Result<Vec<IMMDevice>> {
    // SAFETY: plain calls.
    unsafe {
        let found = all()?.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
        (0..found.GetCount()?)
            .map(|index| found.Item(index))
            .collect()
    }
}

/// `None` if it is not connected.
pub fn by_id(id: &str) -> Option<IMMDevice> {
    // SAFETY: plain calls.
    unsafe {
        let device = all().ok()?.GetDevice(&HSTRING::from(id)).ok()?;
        (device.GetState().ok()? == DEVICE_STATE_ACTIVE).then_some(device)
    }
}

/// It stays the same when the device is connected again.
pub fn id(device: &IMMDevice) -> Result<String> {
    // SAFETY: the text is there until it is freed, which is up to the caller.
    unsafe {
        let id = device.GetId()?;
        let text = id.to_string();
        CoTaskMemFree(Some(id.as_ptr().cast()));
        Ok(text?)
    }
}

pub fn name(device: &IMMDevice) -> Result<String> {
    // SAFETY: plain calls.
    let name = unsafe {
        device
            .OpenPropertyStore(STGM_READ)?
            .GetValue(&PKEY_Device_FriendlyName)?
    };
    Ok(name.to_string())
}

/// A part of the device that does one thing, such as its volume.
pub fn activate<T: Interface>(device: &IMMDevice) -> Result<T> {
    // SAFETY: a plain call.
    unsafe { device.Activate(CLSCTX_ALL, None) }
}
