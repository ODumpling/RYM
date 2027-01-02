//! What the disk knows about files and folders.

use std::ffi::{CStr, CString};
use std::fs::File;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// The attribute of a file that RYM downloaded, with the SHA-256 of the download. It stays with the file in
/// a backup or a move. A file that takes its place does not have it.
const MARK: &CStr = c"user.io.github.odumpling.rym.download";

/// The space on the disk of `folder` for this user. `None` if Linux does not say.
pub fn free_space(folder: &Path) -> Option<u64> {
    let folder = CString::new(folder.as_os_str().as_bytes()).ok()?;
    let mut disk = MaybeUninit::<libc::statvfs64>::uninit();
    // SAFETY: the name ends with a zero. The call fills in all of `disk` if it returns 0.
    let disk = unsafe {
        if libc::statvfs64(folder.as_ptr(), disk.as_mut_ptr()) != 0 {
            return None;
        }
        disk.assume_init()
    };
    Some(disk.f_bavail * disk.f_frsize)
}

pub fn set_mark(file: &File, sha256: &str) -> io::Result<()> {
    let (value, size) = (sha256.as_ptr().cast(), sha256.len());
    // SAFETY: the name ends with a zero, and `value` has `size` bytes.
    match unsafe { libc::fsetxattr(file.as_raw_fd(), MARK.as_ptr(), value, size, 0) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Does not follow a link.
pub fn mark(path: &Path) -> Option<Vec<u8>> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut value = vec![0; 64];
    let (buffer, size) = (value.as_mut_ptr().cast(), value.len());
    // SAFETY: both strings end with a zero, and `buffer` has `size` bytes.
    let size = unsafe { libc::lgetxattr(path.as_ptr(), MARK.as_ptr(), buffer, size) };
    value.truncate(usize::try_from(size).ok()?);
    Some(value)
}
