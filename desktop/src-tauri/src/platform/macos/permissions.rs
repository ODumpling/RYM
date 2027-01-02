//! The permissions of macOS.

use std::cell::Cell;
use std::io;
use std::process::Command;
use std::ptr::NonNull;

use block2::RcBlock;
use core_foundation::base::TCFType;
use core_foundation::dictionary::CFDictionaryRef;
use core_foundation::string::{CFString, CFStringRef};
use objc2_app_kit::{NSWorkspace, NSWorkspaceDidActivateApplicationNotification};
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
use objc2_foundation::NSNotification;
use rym::{audio, hotkey, meeting, paste};

use crate::permissions::{Access, Permission};

const SYSTEM_SETTINGS: &str = "com.apple.systempreferences";

const POST_EVENTS: u32 = 0;
const LISTEN_TO_EVENTS: u32 = 1;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOHIDCheckAccess(request: u32) -> u32;
}

/// Never prompts and leaves no trace. `AXIsProcessTrusted` would add RYM to the list in System
/// Settings as denied.
pub fn access(permission: Permission) -> Access {
    let events = |request| match unsafe { IOHIDCheckAccess(request) } {
        0 => Access::Allowed,
        1 => Access::Denied,
        _ => Access::NotAsked,
    };
    match permission {
        Permission::Microphone => {
            let Some(audio) = (unsafe { AVMediaTypeAudio }) else {
                return Access::Denied;
            };
            match unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio) } {
                AVAuthorizationStatus::Authorized => Access::Allowed,
                AVAuthorizationStatus::NotDetermined => Access::NotAsked,
                _ => Access::Denied,
            }
        }
        Permission::Accessibility => events(POST_EVENTS),
        Permission::InputMonitoring => events(LISTEN_TO_EVENTS),
        Permission::SystemAudio => system_audio_access(),
    }
}

/// Has macOS ask the user. Waits for the answer only for the microphone and the system audio.
pub fn request(permission: Permission) {
    // An error says "no", which `access` reports as well.
    let _ = match permission {
        Permission::Microphone => audio::ensure_microphone_access(),
        Permission::Accessibility => paste::ensure_access(),
        Permission::InputMonitoring => hotkey::ensure_access(),
        Permission::SystemAudio => meeting::ask_for_system_audio(),
    };
}

fn pane(permission: Permission) -> &'static str {
    match permission {
        Permission::Microphone => "Privacy_Microphone",
        Permission::Accessibility => "Privacy_Accessibility",
        Permission::InputMonitoring => "Privacy_ListenEvent",
        Permission::SystemAudio => "Privacy_ScreenCapture",
    }
}

/// macOS has no public way to ask. A tap without the permission works but hears silence, so without
/// this function, RYM can only try, and explain a silence.
fn system_audio_access() -> Access {
    let library = c"/System/Library/PrivateFrameworks/TCC.framework/TCC";
    let check = unsafe {
        let library = libc::dlopen(library.as_ptr(), libc::RTLD_LAZY);
        if library.is_null() {
            return Access::Unknown;
        }
        libc::dlsym(library, c"TCCAccessPreflight".as_ptr())
    };
    if check.is_null() {
        return Access::Unknown;
    }
    type Check = unsafe extern "C" fn(CFStringRef, CFDictionaryRef) -> i32;
    let check: Check = unsafe { std::mem::transmute(check) };
    let service = CFString::from_static_string("kTCCServiceAudioCapture");
    match unsafe { check(service.as_concrete_TypeRef(), std::ptr::null()) } {
        0 => Access::Allowed,
        1 => Access::Denied,
        _ => Access::NotAsked,
    }
}

/// Calls back each time the user leaves System Settings, for as long as RYM runs.
pub fn watch(left: impl Fn() + 'static) {
    let was_there = Cell::new(false);
    let on_activation = RcBlock::new(move |_: NonNull<NSNotification>| {
        let front = NSWorkspace::sharedWorkspace().frontmostApplication();
        let front = front.and_then(|front| front.bundleIdentifier());
        let is_there = front.is_some_and(|id| id.to_string() == SYSTEM_SETTINGS);
        if was_there.replace(is_there) && !is_there {
            left();
        }
    });
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    let observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSWorkspaceDidActivateApplicationNotification),
            None,
            None,
            &on_activation,
        )
    };
    // It watches for as long as the app runs.
    std::mem::forget(observer);
}

/// Opens the part of System Settings for the permission.
pub fn open(permission: Permission) -> io::Result<()> {
    let pane = pane(permission);
    let url = format!("x-apple.systempreferences:com.apple.preference.security?{pane}");
    Command::new("/usr/bin/open").arg(url).status().map(drop)
}
