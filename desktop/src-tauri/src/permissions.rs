//! What macOS lets RYM do, and how the user changes it.
//!
//! A process keeps the first answer that macOS gives it about most permissions. So each time a new
//! process asks: RYM starts itself with [`ARGUMENT`]. The app itself asks only once everything is
//! allowed, so it does not need a relaunch after the user allows the last permission.

use std::cell::Cell;
use std::io::Write;
use std::process::{Command, Stdio};
use std::ptr::NonNull;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use block2::RcBlock;
use core_foundation::base::TCFType;
use core_foundation::dictionary::CFDictionaryRef;
use core_foundation::string::{CFString, CFStringRef};
use objc2_app_kit::{NSWorkspace, NSWorkspaceDidActivateApplicationNotification};
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
use objc2_foundation::NSNotification;
use rym::{audio, hotkey, meeting, paste};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, WebviewWindow};

use crate::dictation;

pub const ARGUMENT: &str = "--permissions";

/// Emitted to every window with the new [`Grant`]s.
const PERMISSIONS_EVENT: &str = "permissions";

const SYSTEM_SETTINGS: &str = "com.apple.systempreferences";

/// The parent of a process whose own parent has ended.
const LAUNCHD: u32 = 1;

const POST_EVENTS: u32 = 0;
const LISTEN_TO_EVENTS: u32 = 1;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOHIDCheckAccess(request: u32) -> u32;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Permission {
    Microphone,
    Accessibility,
    InputMonitoring,
    /// What other apps play. Only meetings use it, and they go on without it.
    SystemAudio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Access {
    Allowed,
    Denied,
    /// macOS has not asked the user yet.
    NotAsked,
    /// macOS does not tell.
    Unknown,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Grant {
    permission: Permission,
    access: Access,
}

impl Permission {
    /// In the order to ask for them. macOS derives Input Monitoring from Accessibility once it has
    /// an answer for that. After a "no" it neither asks about Input Monitoring nor lists RYM there,
    /// so Accessibility comes first.
    const ALL: [Self; 4] = [
        Self::Microphone,
        Self::Accessibility,
        Self::InputMonitoring,
        Self::SystemAudio,
    ];

    fn dictation_needs(self) -> bool {
        match self {
            Self::Microphone => dictation::uses_microphone(),
            Self::Accessibility | Self::InputMonitoring => true,
            Self::SystemAudio => false,
        }
    }

    /// Never prompts and leaves no trace. `AXIsProcessTrusted` would add RYM to the list in System
    /// Settings as denied.
    fn access(self) -> Access {
        let events = |request| match unsafe { IOHIDCheckAccess(request) } {
            0 => Access::Allowed,
            1 => Access::Denied,
            _ => Access::NotAsked,
        };
        match self {
            Self::Microphone => {
                let Some(audio) = (unsafe { AVMediaTypeAudio }) else {
                    return Access::Denied;
                };
                match unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio) } {
                    AVAuthorizationStatus::Authorized => Access::Allowed,
                    AVAuthorizationStatus::NotDetermined => Access::NotAsked,
                    _ => Access::Denied,
                }
            }
            Self::Accessibility => events(POST_EVENTS),
            Self::InputMonitoring => events(LISTEN_TO_EVENTS),
            Self::SystemAudio => system_audio_access(),
        }
    }

    /// Has macOS ask the user. Waits for the answer only for the microphone and the system audio.
    fn request(self) {
        // An error says "no", which `access` reports as well.
        let _ = match self {
            Self::Microphone => audio::ensure_microphone_access(),
            Self::Accessibility => paste::ensure_access(),
            Self::InputMonitoring => hotkey::ensure_access(),
            Self::SystemAudio => meeting::ask_for_system_audio(),
        };
    }

    fn pane(self) -> &'static str {
        match self {
            Self::Microphone => "Privacy_Microphone",
            Self::Accessibility => "Privacy_Accessibility",
            Self::InputMonitoring => "Privacy_ListenEvent",
            Self::SystemAudio => "Privacy_ScreenCapture",
        }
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

/// The part of the new process. Requests a permission if one is given, then prints every grant.
pub fn answer(request: Option<String>) -> Result<()> {
    // A prompt can stay open for long, and the system audio with it. Neither may outlive RYM.
    thread::spawn(|| {
        while std::os::unix::process::parent_id() != LAUNCHD {
            thread::sleep(Duration::from_millis(100));
        }
        std::process::exit(1);
    });
    if let Some(permission) = request {
        serde_json::from_str::<Permission>(&permission)?.request();
    }
    let grants: Vec<_> = Permission::ALL
        .into_iter()
        .map(|permission| Grant {
            permission,
            access: permission.access(),
        })
        .collect();
    std::io::stdout().write_all(&serde_json::to_vec(&grants)?)?;
    Ok(())
}

fn ask(request: Option<Permission>) -> Result<Vec<Grant>> {
    let mut command = Command::new(std::env::current_exe()?);
    command.arg(ARGUMENT).stderr(Stdio::inherit());
    if let Some(permission) = request {
        command.arg(serde_json::to_string(&permission)?);
    }
    let output = command.output()?;
    ensure!(output.status.success(), "the check ended early");
    Ok(serde_json::from_slice(&output.stdout)?)
}

/// Reads the permissions, shows them, and starts or stops dictation to match.
fn refresh(app: &AppHandle) -> Result<Vec<Grant>> {
    static LATEST: Mutex<()> = Mutex::new(());
    let _latest = LATEST.lock().unwrap();
    let grants = ask(None).context("cannot read the permissions")?;
    let _ = app.emit(PERMISSIONS_EVENT, &grants);
    dictation::follow_permissions(app, complete(&grants));
    Ok(grants)
}

fn complete(grants: &[Grant]) -> bool {
    grants
        .iter()
        .filter(|grant| grant.permission.dictation_needs())
        .all(|grant| grant.access == Access::Allowed)
}

/// Whether macOS allows everything that dictation needs.
pub fn allowed(app: &AppHandle) -> Result<bool> {
    refresh(app).map(|grants| complete(&grants))
}

/// Refreshes on another thread.
pub fn recheck(app: &AppHandle) {
    let app = app.clone();
    thread::spawn(move || {
        if let Err(error) = refresh(&app) {
            eprintln!("{error:#}");
        }
    });
}

/// Rechecks each time the user leaves System Settings, for whichever app.
pub fn watch(app: &AppHandle) {
    let app = app.clone();
    let was_there = Cell::new(false);
    let on_activation = RcBlock::new(move |_: NonNull<NSNotification>| {
        let front = NSWorkspace::sharedWorkspace().frontmostApplication();
        let front = front.and_then(|front| front.bundleIdentifier());
        let is_there = front.is_some_and(|id| id.to_string() == SYSTEM_SETTINGS);
        if was_there.replace(is_there) && !is_there {
            recheck(&app);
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

#[tauri::command(async)]
pub fn permissions(app: AppHandle) -> Result<Vec<Grant>, String> {
    refresh(&app).map_err(|error| format!("{error:#}"))
}

#[tauri::command(async)]
pub fn request_permission(
    app: AppHandle,
    settings: WebviewWindow,
    permission: Permission,
) -> Result<(), String> {
    let request = || -> Result<()> {
        // The other prompts lead to System Settings, where the user goes on.
        let has_answer = matches!(permission, Permission::Microphone | Permission::SystemAudio);
        let was_in_front = has_answer && settings.is_focused()?;
        let before = ask(None)?;
        let after = request_and_refresh(&app, permission)?;
        if was_in_front && answered_prompt(permission, &before, &after) {
            let every = Duration::from_millis(100);
            bring_back(|| settings.is_focused(), || settings.set_focus(), every)?;
        }
        Ok(())
    };
    request().map_err(|error| format!("{error:#}"))
}

fn request_and_refresh(app: &AppHandle, permission: Permission) -> Result<Vec<Grant>> {
    ask(Some(permission))?;
    // macOS records that it asked a moment after it shows the prompt.
    for _ in 0..9 {
        let grants = refresh(app)?;
        if access(&grants, permission) != Access::NotAsked {
            return Ok(grants);
        }
        thread::sleep(Duration::from_millis(200));
    }
    refresh(app)
}

/// Has macOS ask for these if it has not yet, one after the other, and returns the answers.
pub fn request_all<const N: usize>(
    app: &AppHandle,
    permissions: [Permission; N],
) -> Result<[Access; N]> {
    let mut grants = refresh(app)?;
    for permission in permissions {
        if matches!(
            access(&grants, permission),
            Access::NotAsked | Access::Unknown
        ) {
            grants = request_and_refresh(app, permission)?;
        }
    }
    Ok(permissions.map(|permission| access(&grants, permission)))
}

fn access(grants: &[Grant], permission: Permission) -> Access {
    let mut grants = grants.iter();
    let grant = grants.find(|grant| grant.permission == permission);
    grant.map_or(Access::Unknown, |grant| grant.access)
}

fn answered_prompt(permission: Permission, before: &[Grant], after: &[Grant]) -> bool {
    let not_asked = |grants| access(grants, permission) == Access::NotAsked;
    not_asked(before) && !not_asked(after)
}

/// After a prompt, macOS activates the app that was in front before RYM, because RYM has no Dock
/// icon. That can come after RYM is back already, so this goes on until RYM stays in front, for at
/// most 2 s.
fn bring_back(
    is_in_front: impl Fn() -> tauri::Result<bool>,
    focus: impl Fn() -> tauri::Result<()>,
    every: Duration,
) -> tauri::Result<()> {
    let mut stayed = 0;
    for _ in 0..20 {
        if is_in_front()? {
            stayed += 1;
            if stayed == 5 {
                break;
            }
        } else {
            stayed = 0;
            focus()?;
        }
        thread::sleep(every);
    }
    Ok(())
}

#[tauri::command(async)]
pub fn open_permission(permission: Permission) -> Result<(), String> {
    let pane = permission.pane();
    let url = format!("x-apple.systempreferences:com.apple.preference.security?{pane}");
    let opened = Command::new("/usr/bin/open").arg(url).status();
    opened.map(drop).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn grants(microphone: Access, accessibility: Access) -> Vec<Grant> {
        [
            (Permission::Microphone, microphone),
            (Permission::Accessibility, accessibility),
        ]
        .map(|(permission, access)| Grant { permission, access })
        .into()
    }

    fn was_answered(before: &[Grant], after: &[Grant]) -> bool {
        answered_prompt(Permission::Microphone, before, after)
    }

    #[test]
    fn only_an_answered_microphone_prompt_brings_settings_back() {
        use Access::*;
        let new = grants(NotAsked, NotAsked);
        for answer in [Allowed, Denied] {
            let answered = grants(answer, NotAsked);
            assert!(was_answered(&new, &answered));
            // Without a prompt, because macOS had the answer.
            assert!(!was_answered(&answered, &answered));
            assert!(!was_answered(&answered, &grants(answer, Denied)));
        }
        // Nobody answered.
        assert!(!was_answered(&new, &new));
        assert!(!was_answered(&new, &grants(NotAsked, Denied)));
    }

    /// Returns how often Settings took the focus and how often it was looked at. Another app comes
    /// in front before each of the looks in `losses`.
    fn run(losses: &[usize], can_focus: bool) -> (usize, usize) {
        let state = RefCell::new((true, 0, 0));
        bring_back(
            || {
                let (front, _, looks) = &mut *state.borrow_mut();
                *front &= !losses.contains(looks);
                *looks += 1;
                Ok(*front)
            },
            || {
                let (front, focused, _) = &mut *state.borrow_mut();
                *front = can_focus;
                *focused += 1;
                Ok(())
            },
            Duration::ZERO,
        )
        .unwrap();
        let (_, focused, looks) = state.into_inner();
        (focused, looks)
    }

    #[test]
    fn settings_comes_back_however_late_macos_activates_the_other_app() {
        assert_eq!(run(&[], true), (0, 5));
        assert_eq!(run(&[0], true), (1, 6));
        assert_eq!(run(&[3], true), (1, 9));
        assert_eq!(run(&[0, 4], true), (2, 10));
    }

    #[test]
    fn it_gives_up_if_macos_keeps_the_other_app_in_front() {
        assert_eq!(run(&[0], false), (20, 20));
    }
}
