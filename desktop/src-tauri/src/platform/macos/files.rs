//! What the disk knows about files and folders.

use std::ffi::{CStr, CString};
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use objc2_foundation::{
    NSNumber, NSURL, NSURLResourceKey, NSURLVolumeAvailableCapacityForImportantUsageKey,
    NSURLVolumeAvailableCapacityKey,
};

/// The attribute of a file that RYM downloaded, with the SHA-256 of the download. It stays with the file in
/// a backup or a move. A file that takes its place does not have it.
const MARK: &CStr = c"io.github.odumpling.rym.download";

/// The space on the disk of `folder`, with what macOS frees by itself when it is needed. `None` if macOS
/// does not say.
pub fn free_space(folder: &Path) -> Option<u64> {
    let url = NSURL::from_directory_path(folder)?;
    let space = |key: &NSURLResourceKey| {
        let mut value = None;
        // SAFETY: the value of both keys is a number, which the cast checks.
        unsafe { url.getResourceValue_forKey_error(&mut value, key) }.ok()?;
        Some(value?.downcast::<NSNumber>().ok()?.unsignedLongLongValue())
    };
    // The second one is 0 on some disks.
    let keys = unsafe {
        [
            NSURLVolumeAvailableCapacityKey,
            NSURLVolumeAvailableCapacityForImportantUsageKey,
        ]
    };
    keys.into_iter().filter_map(space).max()
}

pub fn set_mark(file: &File, sha256: &str) -> io::Result<()> {
    let (value, size) = (sha256.as_ptr().cast(), sha256.len());
    // SAFETY: the name ends with a zero, and `value` has `size` bytes.
    match unsafe { libc::fsetxattr(file.as_raw_fd(), MARK.as_ptr(), value, size, 0, 0) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Does not follow a link.
pub fn mark(path: &Path) -> Option<Vec<u8>> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut value = vec![0; 64];
    let (buffer, size) = (value.as_mut_ptr().cast(), value.len());
    let options = libc::XATTR_NOFOLLOW;
    // SAFETY: both strings end with a zero, and `buffer` has `size` bytes.
    let size = unsafe { libc::getxattr(path.as_ptr(), MARK.as_ptr(), buffer, size, 0, options) };
    value.truncate(usize::try_from(size).ok()?);
    Some(value)
}
