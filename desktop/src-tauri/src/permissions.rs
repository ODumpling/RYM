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
use objc2_app_kit::{NSWorkspace, NSWorkspaceDidActivateApplicationNotification};
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
use objc2_foundation::NSNotification;
use rym::{audio, hotkey, paste};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::dictation;

pub const ARGUMENT: &str = "--permissions";

/// Emitted to every window with the new [`Grant`]s.
const PERMISSIONS_EVENT: &str = "permissions";

const SYSTEM_SETTINGS: &str = "com.apple.systempreferences";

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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Access {
    Allowed,
    Denied,
    /// macOS has not asked the user yet.
    NotAsked,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Grant {
    permission: Permission,
    access: Access,
}

impl Permission {
    /// Those that dictation needs, in the order to ask for them. macOS derives Input Monitoring
    /// from Accessibility once it has an answer for that. After a "no" it neither asks about Input
    /// Monitoring nor lists RYM there, so Accessibility comes first.
    fn needed() -> impl Iterator<Item = Self> {
        [Self::Microphone, Self::Accessibility, Self::InputMonitoring]
            .into_iter()
            .filter(|permission| *permission != Self::Microphone || dictation::uses_microphone())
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
        }
    }

    /// Has macOS ask the user. Waits for the answer only for the microphone.
    fn request(self) {
        // An error says "no", which `access` reports as well.
        let _ = match self {
            Self::Microphone => audio::ensure_microphone_access(),
            Self::Accessibility => paste::ensure_access(),
            Self::InputMonitoring => hotkey::ensure_access(),
        };
    }

    fn pane(self) -> &'static str {
        match self {
            Self::Microphone => "Privacy_Microphone",
            Self::Accessibility => "Privacy_Accessibility",
            Self::InputMonitoring => "Privacy_ListenEvent",
        }
    }
}

/// The part of the new process. Requests a permission if one is given, then prints every grant.
pub fn answer(request: Option<String>) -> Result<()> {
    if let Some(permission) = request {
        serde_json::from_str::<Permission>(&permission)?.request();
    }
    let grants: Vec<_> = Permission::needed()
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
    grants.iter().all(|grant| grant.access == Access::Allowed)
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
pub fn request_permission(app: AppHandle, permission: Permission) -> Result<(), String> {
    let request = || -> Result<()> {
        ask(Some(permission))?;
        // macOS records that it asked a moment after it shows the prompt.
        for _ in 0..10 {
            let asked =
                |grant: &Grant| grant.permission != permission || grant.access != Access::NotAsked;
            if refresh(&app)?.iter().all(asked) {
                break;
            }
            thread::sleep(Duration::from_millis(200));
        }
        Ok(())
    };
    request().map_err(|error| format!("{error:#}"))
}

#[tauri::command(async)]
pub fn open_permission(permission: Permission) -> Result<(), String> {
    let pane = permission.pane();
    let url = format!("x-apple.systempreferences:com.apple.preference.security?{pane}");
    let opened = Command::new("/usr/bin/open").arg(url).status();
    opened.map(drop).map_err(|error| error.to_string())
}
