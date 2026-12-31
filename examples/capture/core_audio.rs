//! The few Core Audio properties that cpal does not expose.

use std::ptr::{NonNull, null};

use anyhow::{Result, ensure};
use objc2_core_audio::{
    AudioObjectGetPropertyData, AudioObjectID, AudioObjectPropertyAddress,
    kAudioDevicePropertyDeviceIsRunningSomewhere, kAudioHardwarePropertyDefaultInputDevice,
    kAudioHardwarePropertyTranslatePIDToProcessObject, kAudioObjectPropertyElementMain,
    kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject, kAudioProcessPropertyIsRunningInput,
};

const SYSTEM: AudioObjectID = kAudioObjectSystemObject as AudioObjectID;

fn address(selector: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    }
}

fn get<T: Default>(object: AudioObjectID, selector: u32) -> Result<T> {
    get_for(object, selector, None::<&()>)
}

fn get_for<Q, T: Default>(
    object: AudioObjectID,
    selector: u32,
    qualifier: Option<&Q>,
) -> Result<T> {
    let mut value = T::default();
    let mut size = size_of::<T>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address(selector)),
            qualifier.map_or(0, |_| size_of::<Q>() as u32),
            qualifier.map_or(null(), |qualifier| std::ptr::from_ref(qualifier).cast()),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        )
    };
    ensure!(status == 0, "Core Audio error {status}");
    Ok(value)
}

pub fn default_input() -> Result<AudioObjectID> {
    get(SYSTEM, kAudioHardwarePropertyDefaultInputDevice)
}

/// Whether any app runs the default input.
pub fn input_runs_anywhere() -> Result<bool> {
    let running: u32 = get(
        default_input()?,
        kAudioDevicePropertyDeviceIsRunningSomewhere,
    )?;
    Ok(running != 0)
}

/// Whether macOS counts this process as recording. The orange indicator follows this.
pub fn this_process_records() -> Result<bool> {
    let pid = std::process::id();
    let process: AudioObjectID = get_for(
        SYSTEM,
        kAudioHardwarePropertyTranslatePIDToProcessObject,
        Some(&pid),
    )?;
    let running: u32 = get(process, kAudioProcessPropertyIsRunningInput)?;
    Ok(running != 0)
}
