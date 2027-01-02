//! Files that only this user may read, and the rest of what Linux and macOS do alike.

use std::ffi::CString;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileExt, OpenOptionsExt};
use std::path::Path;

use crate::review::LocalTime;

/// Creates a folder that only this user may read. Without `parents`, it must not exist yet.
pub fn private_folder(path: &Path, parents: bool) -> io::Result<()> {
    DirBuilder::new()
        .mode(0o700)
        .recursive(parents)
        .create(path)
}

/// Creates a file that only this user may read, to write at its end.
pub fn new_private_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.append(true).create_new(true).mode(0o600).open(path)
}

/// Fills `bytes` with what the file has from `start` on.
pub fn read_at(file: &File, bytes: &mut [u8], start: u64) -> io::Result<()> {
    file.read_exact_at(bytes, start)
}

/// The bytes that this user can still write to the disk with this folder.
pub fn free_space(folder: &Path) -> io::Result<u64> {
    let name = CString::new(folder.as_os_str().as_bytes())?;
    let mut disk = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: both pointers are valid, and `disk` is written if it returns 0.
    let disk = unsafe {
        if libc::statvfs(name.as_ptr(), disk.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        disk.assume_init()
    };
    // It has 32 bits on a Mac.
    #[allow(clippy::useless_conversion)]
    let free = u64::from(disk.f_bavail);
    Ok(free * disk.f_frsize)
}

/// This many seconds after the start of 1970, in the time zone of this computer.
pub fn local_time(seconds: u64) -> LocalTime {
    let seconds = seconds as libc::time_t;
    // SAFETY: a `tm` can be all zeros, and both pointers are valid.
    let time = unsafe {
        let mut time = std::mem::zeroed();
        libc::localtime_r(&seconds, &mut time);
        time
    };
    LocalTime {
        year: time.tm_year + 1900,
        month: time.tm_mon as u32 + 1,
        day: time.tm_mday as u32,
        weekday: time.tm_wday as usize,
        hour: time.tm_hour as u32,
        minute: time.tm_min as u32,
    }
}
