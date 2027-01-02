//! Files that only this user may read. The folder of RYM is in the profile of the user, which Windows
//! keeps from others, and what is in it gets the same permissions.

use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::windows::fs::FileExt;
use std::path::Path;

use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::core::HSTRING;

use crate::review::LocalTime;

/// Without `parents`, the folder must not exist yet.
pub fn private_folder(path: &Path, parents: bool) -> io::Result<()> {
    DirBuilder::new().recursive(parents).create(path)
}

/// Creates a file to write at its end.
pub fn new_private_file(path: &Path) -> io::Result<File> {
    OpenOptions::new().append(true).create_new(true).open(path)
}

/// Fills `bytes` with what the file has from `start` on.
pub fn read_at(file: &File, mut bytes: &mut [u8], mut start: u64) -> io::Result<()> {
    while !bytes.is_empty() {
        let count = file.seek_read(bytes, start)?;
        if count == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        bytes = &mut bytes[count..];
        start += count as u64;
    }
    Ok(())
}

/// The bytes that this user can still write to the disk with this folder.
pub fn free_space(folder: &Path) -> io::Result<u64> {
    let mut free = 0;
    // SAFETY: both pointers are valid.
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(folder), Some(&mut free), None, None)? };
    Ok(free)
}

/// This many seconds after the start of 1970, in the time zone of this computer.
pub fn local_time(seconds: u64) -> LocalTime {
    /// Windows counts 100 ns since 1601.
    const START_OF_1970: u64 = 11_644_473_600;
    let ticks = (seconds + START_OF_1970) * 10_000_000;
    let ticks = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut world, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: all pointers are valid. They fail only for a time that no meeting has.
    unsafe {
        let _ = FileTimeToSystemTime(&ticks, &mut world);
        let _ = SystemTimeToTzSpecificLocalTime(None, &world, &mut local);
    }
    LocalTime {
        year: local.wYear.into(),
        month: local.wMonth.into(),
        day: local.wDay.into(),
        weekday: local.wDayOfWeek.into(),
        hour: local.wHour.into(),
        minute: local.wMinute.into(),
    }
}
