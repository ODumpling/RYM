//! What Linux lets RYM do. It has no permissions for apps, but two things can be out of reach:
//!
//! - The keyboard, which only the group `input` may watch. This is `InputMonitoring`.
//! - The clipboard and the focus, which not every desktop shows to other apps. This is `Accessibility`.

use std::ffi::CStr;
use std::io;
use std::process::Command;

use rym::{hotkey, paste};

use crate::permissions::{Access, Permission};

const GROUP: &CStr = c"input";

pub fn access(permission: Permission) -> Access {
    match permission {
        Permission::Microphone | Permission::SystemAudio => Access::Allowed,
        Permission::Accessibility if paste::ensure_access().is_ok() => Access::Allowed,
        Permission::Accessibility => Access::Denied,
        Permission::InputMonitoring if hotkey::ensure_access().is_ok() => Access::Allowed,
        // The user is in the group already. That counts once they log in again.
        Permission::InputMonitoring if is_in_group() => Access::Denied,
        Permission::InputMonitoring => Access::NotAsked,
    }
}

/// Has the desktop ask for the password of an administrator, and waits for the answer.
pub fn request(permission: Permission) {
    if permission != Permission::InputMonitoring {
        return;
    }
    let Some(user) = user() else {
        return;
    };
    // An error says "no", which `access` reports as well.
    let _ = Command::new("pkexec")
        .args(["usermod", "--append", "--groups"])
        .arg(GROUP.to_string_lossy().as_ref())
        .arg("--")
        .arg(user)
        .status();
}

/// There are no settings to open. The window says what to do.
pub fn open(_: Permission) -> io::Result<()> {
    Ok(())
}

/// Nothing changes before the user logs in again.
pub fn watch(_: impl Fn() + 'static) {}

fn user() -> Option<String> {
    // SAFETY: the record stays as it is until the next call, and nothing else here makes one.
    unsafe {
        let user = libc::getpwuid(libc::getuid()).as_ref()?;
        Some(CStr::from_ptr(user.pw_name).to_str().ok()?.to_owned())
    }
}

/// What the system has on file, not what this process got when the user logged in.
fn is_in_group() -> bool {
    let Some(user) = user() else {
        return false;
    };
    // SAFETY: the record stays as it is until the next call, and its list ends with a null.
    unsafe {
        let Some(group) = libc::getgrnam(GROUP.as_ptr()).as_ref() else {
            return false;
        };
        let mut member = group.gr_mem;
        while let Some(name) = (*member).as_ref() {
            if CStr::from_ptr(name).to_bytes() == user.as_bytes() {
                return true;
            }
            member = member.add(1);
        }
    }
    false
}
