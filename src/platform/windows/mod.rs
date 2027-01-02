//! Windows 10 1809 and later.

use std::path::PathBuf;
use std::sync::OnceLock;

use windows::Win32::System::Com::{CO_MTA_USAGE_COOKIE, CoIncrementMTAUsage};
use windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTimePrecise;

pub mod audio;
mod clipboard;
pub mod devices;
mod endpoints;
pub mod files;
pub mod hotkey;
pub mod keys;
#[path = "../portable/matrix.rs"]
pub mod matrix;
pub mod paste;
pub mod quiet;
#[path = "../portable/run_loop.rs"]
pub mod run_loop;
pub mod target;
mod window;

/// The clock that stands still while the computer sleeps.
pub fn nanos() -> u64 {
    // SAFETY: it only returns a number.
    unsafe { QueryUnbiasedInterruptTimePrecise() * 100 }
}

pub fn data_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("rym"))
}

/// Lets every thread of this process use COM, whether it has set that up or not.
fn use_com() -> windows::core::Result<()> {
    struct Cookie(#[allow(dead_code)] CO_MTA_USAGE_COOKIE);
    // SAFETY: it is a number, and nobody uses it.
    unsafe impl Send for Cookie {}
    unsafe impl Sync for Cookie {}
    static USAGE: OnceLock<windows::core::Result<Cookie>> = OnceLock::new();
    // SAFETY: nothing ends the usage again.
    let usage = USAGE.get_or_init(|| unsafe { CoIncrementMTAUsage().map(Cookie) });
    usage.as_ref().map(|_| ()).map_err(Clone::clone)
}
