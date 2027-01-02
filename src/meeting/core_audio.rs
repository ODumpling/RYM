//! The inputs of a meeting on real hardware.
//!
//! The sound of the Mac comes from a process tap, which needs macOS 14.2. A tap can be read only
//! through an aggregate device. This one holds the tap alone and no output device, so it goes on when
//! the user changes the output.

use std::cell::Cell;
use std::ffi::CStr;
use std::ptr::{NonNull, null};
use std::sync::OnceLock;

use anyhow::{Context, Result, ensure};
use block2::RcBlock;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{Message, msg_send};
use objc2_core_audio::{
    AudioDeviceCreateIOProcIDWithBlock, AudioDeviceDestroyIOProcID, AudioDeviceIOProcID,
    AudioDeviceStart, AudioDeviceStop, AudioHardwareCreateAggregateDevice,
    AudioHardwareDestroyAggregateDevice, AudioObjectAddPropertyListenerBlock,
    AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectID,
    AudioObjectPropertyAddress, AudioObjectPropertySelector, AudioObjectSetPropertyData,
    kAudioAggregateDeviceIsPrivateKey, kAudioAggregateDeviceNameKey,
    kAudioAggregateDeviceTapListKey, kAudioAggregateDeviceUIDKey, kAudioDevicePropertyDeviceUID,
    kAudioDevicePropertyMute, kAudioDevicePropertyNominalSampleRate, kAudioDevicePropertyStreams,
    kAudioHardwarePropertyDefaultInputDevice, kAudioHardwarePropertyDefaultOutputDevice,
    kAudioHardwarePropertyDevices, kAudioHardwarePropertyProcessObjectList,
    kAudioHardwarePropertyTranslateUIDToDevice, kAudioObjectPropertyElementMain,
    kAudioObjectPropertyName, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyScopeInput,
    kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject, kAudioObjectUnknown,
    kAudioProcessPropertyBundleID, kAudioProcessPropertyIsRunningInput,
    kAudioProcessPropertyIsRunningOutput, kAudioSubTapUIDKey,
};
use objc2_core_audio_types::{AudioBuffer, AudioBufferList, AudioTimeStamp};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, NSUUID};
use serde::{Deserialize, Serialize};

use super::{HostTime, Inputs, Opened, Sink, Track};

/// The first sound of a microphone can be from when it last ran.
const STALE_FRAMES: usize = 512;

const SYSTEM: AudioObjectID = kAudioObjectSystemObject as AudioObjectID;

/// Before the UID of a device that RYM makes, which is no input to choose.
const OWN: &str = "rym-meeting-";

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioHardwareCreateProcessTap(description: &AnyObject, tap: &mut AudioObjectID) -> i32;
    fn AudioHardwareDestroyProcessTap(tap: AudioObjectID) -> i32;
}

unsafe extern "C" {
    fn mach_absolute_time() -> u64;
    fn mach_timebase_info(info: &mut Timebase) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Timebase {
    numerator: u32,
    denominator: u32,
}

pub fn now() -> HostTime {
    from_ticks(unsafe { mach_absolute_time() })
}

fn from_ticks(ticks: u64) -> HostTime {
    static TIMEBASE: OnceLock<Timebase> = OnceLock::new();
    let base = TIMEBASE.get_or_init(|| {
        let mut base = Timebase::default();
        unsafe { mach_timebase_info(&mut base) };
        base
    });
    let nanos = u128::from(ticks) * u128::from(base.numerator) / u128::from(base.denominator);
    HostTime(nanos as u64)
}

/// An input that the user can choose.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputDevice {
    /// The UID of Core Audio. It stays the same when the input is connected again.
    pub id: String,
    pub name: String,
}

/// The connected inputs. This starts none of them.
pub fn inputs() -> Vec<InputDevice> {
    let has_input = |device: &AudioObjectID| {
        let streams = AudioObjectPropertyAddress {
            mScope: kAudioObjectPropertyScopeInput,
            ..global(kAudioDevicePropertyStreams)
        };
        !list(*device, streams).is_empty()
    };
    let devices = list(SYSTEM, global(kAudioHardwarePropertyDevices));
    let inputs = devices.into_iter().filter(has_input).filter_map(|device| {
        Some(InputDevice {
            id: text(device, kAudioDevicePropertyDeviceUID).ok()?,
            name: text(device, kAudioObjectPropertyName).ok()?,
        })
    });
    inputs.filter(|input| !input.id.starts_with(OWN)).collect()
}

pub fn default_input_name() -> Option<String> {
    text(default_input()?, kAudioObjectPropertyName).ok()
}

/// Calls back on any thread when an input comes or goes, or another one is the default.
pub fn watch_inputs(changed: impl Fn() + Send + Sync + 'static) -> Result<()> {
    let changed = RcBlock::new(move |_: u32, _: NonNull<AudioObjectPropertyAddress>| changed());
    for selector in [
        kAudioHardwarePropertyDevices,
        kAudioHardwarePropertyDefaultInputDevice,
    ] {
        // Core Audio keeps the block.
        ok(unsafe {
            AudioObjectAddPropertyListenerBlock(
                SYSTEM,
                NonNull::from(&global(selector)),
                None,
                RcBlock::as_ptr(&changed),
            )
        })?;
    }
    Ok(())
}

/// The output that [`mute_output`] muted. Dropping it lets the sound go on.
pub struct Muted(AudioObjectID);

/// Mutes the default output, or returns `None` if the user already has. Fails for an output that macOS
/// cannot mute, such as most displays.
pub fn mute_output() -> Result<Option<Muted>> {
    let device = unsafe { get(SYSTEM, kAudioHardwarePropertyDefaultOutputDevice, 0) }?;
    let mut muted = 0u32;
    let mut size = size_of_val(&muted) as u32;
    ok(unsafe {
        AudioObjectGetPropertyData(
            device,
            NonNull::from(&MUTE),
            0,
            null(),
            NonNull::from(&mut size),
            NonNull::from(&mut muted).cast(),
        )
    })
    .context("this output has no mute")?;
    if muted != 0 {
        return Ok(None);
    }
    set_mute(device, true)?;
    Ok(Some(Muted(device)))
}

impl Drop for Muted {
    fn drop(&mut self) {
        // Fails for a device that is gone, and then there is nothing to unmute.
        let _ = set_mute(self.0, false);
    }
}

const MUTE: AudioObjectPropertyAddress = AudioObjectPropertyAddress {
    mSelector: kAudioDevicePropertyMute,
    mScope: kAudioObjectPropertyScopeOutput,
    mElement: kAudioObjectPropertyElementMain,
};

fn set_mute(device: AudioObjectID, muted: bool) -> Result<()> {
    let mut muted = u32::from(muted);
    ok(unsafe {
        AudioObjectSetPropertyData(
            device,
            NonNull::from(&MUTE),
            0,
            null(),
            size_of_val(&muted) as u32,
            NonNull::from(&mut muted).cast(),
        )
    })
}

/// A microphone and a tap of all apps. macOS must allow both, or they record silence. It asks the
/// user when the tap is first opened, and blocks that call until the answer.
pub struct CoreAudio {
    /// Returns the ID of an [`InputDevice`]. The meeting changes over when this does. The default input
    /// stands in while that one is not connected.
    pub microphone: Box<dyn Fn() -> Option<String> + Send>,
}

impl Inputs for CoreAudio {
    fn current(&mut self, track: Track) -> Option<u64> {
        match track {
            Track::Microphone => {
                let device = self.microphone()?;
                // A new sample rate needs a new input too.
                let rate = sample_rate(device).ok()?;
                Some(u64::from(device) << 32 | u64::from(rate))
            }
            // It follows the output by itself.
            Track::System => Some(0),
        }
    }

    fn open(&mut self, track: Track, sink: Sink) -> Result<Opened> {
        match track {
            Track::Microphone => {
                let device = self
                    .microphone()
                    .context("no microphone; connect or enable one")?;
                let name =
                    text(device, kAudioObjectPropertyName).unwrap_or_else(|_| "Microphone".into());
                let rate = sample_rate(device)?;
                let running = Running::start(device, STALE_FRAMES, rate, move |at, samples| {
                    sink.hear(at, samples)
                })
                .with_context(|| format!("cannot start {name}"))?;
                Ok(Opened {
                    name,
                    rate,
                    guard: Box::new(running),
                })
            }
            Track::System => {
                let tap = Tap::new().context("cannot open the system audio")?;
                let rate = sample_rate(tap.device)?;
                let running = Running::start(tap.device, 0, rate, move |at, samples| {
                    sink.hear(at, samples)
                })
                .context("cannot start the system audio")?;
                Ok(Opened {
                    name: "System audio".into(),
                    rate,
                    // In this order: the device stops before the tap goes.
                    guard: Box::new((running, tap)),
                })
            }
        }
    }

    fn is_playing(&mut self) -> bool {
        processes()
            .into_iter()
            .any(|process| runs(process, kAudioProcessPropertyIsRunningOutput))
    }
}

fn processes() -> Vec<AudioObjectID> {
    list(SYSTEM, global(kAudioHardwarePropertyProcessObjectList))
}

/// The property must be one of those that say whether a process uses an input or an output.
fn runs(process: AudioObjectID, selector: AudioObjectPropertySelector) -> bool {
    let runs = unsafe { get(process, selector, 0u32) };
    runs.is_ok_and(|runs| runs == 1)
}

/// A process that uses sound now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioUser {
    /// Its bundle identifier. A helper of an app has its own.
    pub bundle: String,
    pub input: bool,
    pub output: bool,
}

/// Needs no permission and hears nothing. Leaves out a process without a bundle.
pub fn audio_users() -> Vec<AudioUser> {
    let user = |process| {
        let input = runs(process, kAudioProcessPropertyIsRunningInput);
        let output = runs(process, kAudioProcessPropertyIsRunningOutput);
        if !input && !output {
            return None;
        }
        Some(AudioUser {
            bundle: text(process, kAudioProcessPropertyBundleID).ok()?,
            input,
            output,
        })
    };
    processes().into_iter().filter_map(user).collect()
}

impl CoreAudio {
    fn microphone(&self) -> Option<AudioObjectID> {
        let chosen = (self.microphone)().and_then(|id| find(&id));
        chosen.or_else(default_input)
    }
}

/// Has macOS ask the user if it has not yet, and waits for the answer. macOS then waits a minute.
pub fn ask_for_system_audio() -> Result<()> {
    let tap = Tap::new()?;
    Running::start(tap.device, 0, 1, |_, _| {}).map(drop)
}

/// A device that calls back with its sound until this is dropped.
struct Running {
    device: AudioObjectID,
    callback: AudioDeviceIOProcID,
}

impl Running {
    fn start(
        device: AudioObjectID,
        skip: usize,
        rate: u32,
        hear: impl Fn(HostTime, Vec<f32>) + 'static,
    ) -> Result<Self> {
        let left = Cell::new(skip);
        let on_sound = RcBlock::new(
            move |_: NonNull<AudioTimeStamp>,
                  input: NonNull<AudioBufferList>,
                  time: NonNull<AudioTimeStamp>,
                  _: NonNull<AudioBufferList>,
                  _: NonNull<AudioTimeStamp>| {
                let mut samples = unsafe { mono(input) };
                let stale = left.get().min(samples.len());
                left.set(left.get() - stale);
                samples.drain(..stale);
                if !samples.is_empty() {
                    let at = from_ticks(unsafe { time.as_ref() }.mHostTime);
                    let stale = stale as u64 * 1_000_000_000 / u64::from(rate);
                    hear(HostTime(at.0 + stale), samples);
                }
            },
        );
        let mut callback: AudioDeviceIOProcID = None;
        // Core Audio keeps the block until the callback is destroyed.
        ok(unsafe {
            AudioDeviceCreateIOProcIDWithBlock(
                NonNull::from(&mut callback),
                device,
                None,
                RcBlock::as_ptr(&on_sound),
            )
        })?;
        let running = Self { device, callback };
        ok(unsafe { AudioDeviceStart(device, callback) })?;
        Ok(running)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // Both fail for a device that is gone, and then there is nothing to release.
        unsafe {
            AudioDeviceStop(self.device, self.callback);
            AudioDeviceDestroyIOProcID(self.device, self.callback);
        }
    }
}

/// The average of all channels.
unsafe fn mono(list: NonNull<AudioBufferList>) -> Vec<f32> {
    let list = list.as_ptr();
    let buffers: &[AudioBuffer] = unsafe {
        std::slice::from_raw_parts(
            (&raw const (*list).mBuffers).cast(),
            (*list).mNumberBuffers as usize,
        )
    };
    let mut mixed = Vec::new();
    let mut channels = 0;
    for buffer in buffers {
        let width = buffer.mNumberChannels as usize;
        if buffer.mData.is_null() || width == 0 {
            continue;
        }
        let samples: &[f32] = unsafe {
            std::slice::from_raw_parts(
                buffer.mData.cast(),
                buffer.mDataByteSize as usize / size_of::<f32>(),
            )
        };
        mixed.resize(mixed.len().max(samples.len() / width), 0.0);
        for (mixed, frame) in mixed.iter_mut().zip(samples.chunks_exact(width)) {
            *mixed += frame.iter().sum::<f32>();
        }
        channels += width;
    }
    mixed
        .iter_mut()
        .for_each(|sample| *sample /= channels as f32);
    mixed
}

/// Hears every app. Neither the tap nor its device is visible to other apps, and macOS removes both
/// if RYM crashes.
struct Tap {
    tap: AudioObjectID,
    device: AudioObjectID,
}

impl Tap {
    fn new() -> Result<Self> {
        let class = AnyClass::get(c"CATapDescription").context("needs macOS 14.2")?;
        let nobody = NSArray::<NSNumber>::new();
        let description: Retained<AnyObject> = unsafe {
            let new: Allocated<AnyObject> = msg_send![class, alloc];
            msg_send![new, initMonoGlobalTapButExcludeProcesses: &*nobody]
        };
        let name = NSString::from_str("RYM meeting");
        let uid: Retained<NSUUID> = unsafe {
            let _: () = msg_send![&description, setName: &*name];
            let _: () = msg_send![&description, setPrivate: true];
            msg_send![&description, UUID]
        };
        let mut tap = Self {
            tap: kAudioObjectUnknown,
            device: kAudioObjectUnknown,
        };
        ok(unsafe { AudioHardwareCreateProcessTap(&description, &mut tap.tap) })?;

        let part = dictionary(&[(kAudioSubTapUIDKey, object(uid.UUIDString()))]);
        let parts = NSArray::from_retained_slice(&[part]);
        let device = dictionary(&[
            (kAudioAggregateDeviceNameKey, object(name)),
            (
                kAudioAggregateDeviceUIDKey,
                object(NSString::from_str(&format!(
                    "{OWN}{}",
                    NSUUID::new().UUIDString()
                ))),
            ),
            (
                kAudioAggregateDeviceIsPrivateKey,
                object(NSNumber::new_bool(true)),
            ),
            (kAudioAggregateDeviceTapListKey, object(parts)),
        ]);
        // A CFDictionary and an NSDictionary are the same.
        let device = unsafe { &*Retained::as_ptr(&device).cast() };
        ok(unsafe { AudioHardwareCreateAggregateDevice(device, NonNull::from(&mut tap.device)) })?;
        Ok(tap)
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        unsafe {
            if self.device != kAudioObjectUnknown {
                AudioHardwareDestroyAggregateDevice(self.device);
            }
            if self.tap != kAudioObjectUnknown {
                AudioHardwareDestroyProcessTap(self.tap);
            }
        }
    }
}

fn object<T: Message>(object: Retained<T>) -> Retained<AnyObject> {
    unsafe { Retained::cast_unchecked(object) }
}

fn dictionary(
    entries: &[(&CStr, Retained<AnyObject>)],
) -> Retained<NSDictionary<NSString, AnyObject>> {
    let keys: Vec<_> = entries
        .iter()
        .map(|(key, _)| NSString::from_str(key.to_str().expect("Apple's keys are ASCII")))
        .collect();
    let keys: Vec<_> = keys.iter().map(|key| &**key).collect();
    let values: Vec<_> = entries.iter().map(|(_, value)| &**value).collect();
    NSDictionary::from_slices(&keys, &values)
}

fn default_input() -> Option<AudioObjectID> {
    let device = unsafe { get(SYSTEM, kAudioHardwarePropertyDefaultInputDevice, 0) };
    device.ok().filter(|device| *device != kAudioObjectUnknown)
}

/// The device with this UID, if it is connected.
fn find(uid: &str) -> Option<AudioObjectID> {
    let uid = NSString::from_str(uid);
    let selector = kAudioHardwarePropertyTranslateUIDToDevice;
    let device = unsafe { get_for(SYSTEM, selector, Some(&uid), kAudioObjectUnknown) };
    device.ok().filter(|device| *device != kAudioObjectUnknown)
}

fn sample_rate(device: AudioObjectID) -> Result<u32> {
    let rate = unsafe { get(device, kAudioDevicePropertyNominalSampleRate, 0.0f64) }?;
    ensure!(rate >= 1000.0, "the input has no sample rate");
    Ok(rate as u32)
}

/// The property must be a string.
fn text(device: AudioObjectID, selector: AudioObjectPropertySelector) -> Result<String> {
    let text: *mut NSString = unsafe { get(device, selector, std::ptr::null_mut()) }?;
    let text = unsafe { Retained::from_raw(text) }.context("the input has no name")?;
    Ok(text.to_string())
}

/// `T` must be the type of the property.
unsafe fn get<T>(
    object: AudioObjectID,
    selector: AudioObjectPropertySelector,
    value: T,
) -> Result<T> {
    unsafe { get_for(object, selector, None, value) }
}

/// `T` must be the type of the property, and `of` what it asks for.
unsafe fn get_for<T>(
    object: AudioObjectID,
    selector: AudioObjectPropertySelector,
    of: Option<&NSString>,
    mut value: T,
) -> Result<T> {
    let address = global(selector);
    let mut size = size_of::<T>() as u32;
    ok(unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address),
            of.map_or(0, |_| size_of::<&NSString>() as u32),
            (&raw const of).cast(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        )
    })?;
    Ok(value)
}

/// The objects in a property, or none if it cannot be read.
fn list(object: AudioObjectID, address: AudioObjectPropertyAddress) -> Vec<AudioObjectID> {
    let mut size = 0;
    let read = unsafe {
        AudioObjectGetPropertyDataSize(
            object,
            NonNull::from(&address),
            0,
            null(),
            NonNull::from(&mut size),
        )
    };
    if read != 0 {
        return Vec::new();
    }
    let mut objects = vec![kAudioObjectUnknown; size as usize / size_of::<AudioObjectID>()];
    size = size_of_val(&*objects) as u32;
    let read = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address),
            0,
            null(),
            NonNull::from(&mut size),
            NonNull::new_unchecked(objects.as_mut_ptr()).cast(),
        )
    };
    let count = if read == 0 { size as usize } else { 0 } / size_of::<AudioObjectID>();
    objects.truncate(count);
    objects
}

fn global(selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    }
}

fn ok(status: i32) -> Result<()> {
    ensure!(status == 0, "Core Audio error {status}");
    Ok(())
}
