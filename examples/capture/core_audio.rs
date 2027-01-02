//! The few Core Audio properties that cpal does not expose.

use std::ffi::CStr;
use std::ptr::{NonNull, null};

use anyhow::{Result, ensure};
use core_foundation::array::CFArray;
use core_foundation::base::{CFType, TCFType};
use core_foundation::dictionary::CFDictionary;
use core_foundation::string::{CFString, CFStringRef};
use objc2_core_audio::{
    AudioHardwareCreateAggregateDevice, AudioHardwareDestroyAggregateDevice,
    AudioObjectGetPropertyData, AudioObjectID, AudioObjectPropertyAddress,
    AudioObjectSetPropertyData, kAudioAggregateDeviceMainSubDeviceKey,
    kAudioAggregateDeviceNameKey, kAudioAggregateDeviceSubDeviceListKey,
    kAudioAggregateDeviceUIDKey, kAudioDevicePropertyDeviceIsRunningSomewhere,
    kAudioDevicePropertyDeviceUID, kAudioDevicePropertyNominalSampleRate,
    kAudioHardwarePropertyDefaultInputDevice, kAudioHardwarePropertyTranslatePIDToProcessObject,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject,
    kAudioProcessPropertyIsRunningInput, kAudioSubDeviceUIDKey,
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

fn set<T>(object: AudioObjectID, selector: u32, mut value: T) -> Result<()> {
    let status = unsafe {
        AudioObjectSetPropertyData(
            object,
            NonNull::from(&address(selector)),
            0,
            null(),
            size_of::<T>() as u32,
            NonNull::from(&mut value).cast(),
        )
    };
    ensure!(status == 0, "Core Audio error {status}");
    Ok(())
}

pub fn set_default_input(device: AudioObjectID) -> Result<()> {
    set(SYSTEM, kAudioHardwarePropertyDefaultInputDevice, device)
}

pub fn sample_rate(device: AudioObjectID) -> Result<f64> {
    get(device, kAudioDevicePropertyNominalSampleRate)
}

pub fn set_sample_rate(device: AudioObjectID, rate: f64) -> Result<()> {
    set(device, kAudioDevicePropertyNominalSampleRate, rate)
}

/// An input device that hears what another one hears. Dropping it is, to Core Audio, the same as
/// unplugging it.
pub struct SecondInput(pub AudioObjectID);

impl Drop for SecondInput {
    fn drop(&mut self) {
        let status = unsafe { AudioHardwareDestroyAggregateDevice(self.0) };
        if status != 0 {
            eprintln!("cannot remove the second input: Core Audio error {status}");
        }
    }
}

pub fn create_second_input(microphone: AudioObjectID) -> Result<SecondInput> {
    let key = |key: &CStr| CFString::new(key.to_str().unwrap());
    let uid: usize = get(microphone, kAudioDevicePropertyDeviceUID)?;
    let uid = unsafe { CFString::wrap_under_create_rule(uid as CFStringRef) };
    let part = CFDictionary::from_CFType_pairs(&[(key(kAudioSubDeviceUIDKey), uid.as_CFType())]);
    let own_uid = format!("rym-capture-check-{}", std::process::id());
    let text = |text: &str| CFString::new(text).as_CFType();
    let description: CFDictionary<CFString, CFType> = CFDictionary::from_CFType_pairs(&[
        (key(kAudioAggregateDeviceNameKey), text("RYM capture check")),
        (key(kAudioAggregateDeviceUIDKey), text(&own_uid)),
        (key(kAudioAggregateDeviceMainSubDeviceKey), uid.as_CFType()),
        (
            key(kAudioAggregateDeviceSubDeviceListKey),
            CFArray::from_CFTypes(&[part]).as_CFType(),
        ),
    ]);
    let mut device = 0;
    let status = unsafe {
        AudioHardwareCreateAggregateDevice(
            &*description.as_concrete_TypeRef().cast(),
            NonNull::from(&mut device),
        )
    };
    ensure!(status == 0, "Core Audio error {status}");
    Ok(SecondInput(device))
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
