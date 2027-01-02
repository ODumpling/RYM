//! Windows does not tell whether a pipe has room. So this tries to write without waiting, and looks again
//! after a moment. The mode for that belongs to the parent too, so it is there only for each try.

use std::fs::File;
use std::io::{self, ErrorKind, Write};
use std::os::windows::io::{AsHandle, AsRawHandle};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Pipes::{
    GetNamedPipeHandleStateW, NAMED_PIPE_MODE, PIPE_NOWAIT, SetNamedPipeHandleState,
};

const RETRY: Duration = Duration::from_millis(10);

pub fn stdout() -> io::Result<File> {
    Ok(io::stdout().as_handle().try_clone_to_owned()?.into())
}

/// Waits until something can be written. Only a write can tell, so this writes a space, which may come
/// before any JSON.
pub fn wait(mut file: &File) {
    while matches!(try_write(&mut file, b" "), Ok(0)) {
        thread::sleep(RETRY);
    }
}

/// Writes the start of `bytes`. `WouldBlock` if that is not possible until then.
pub fn write(mut file: &File, bytes: &[u8], until: Instant) -> io::Result<usize> {
    loop {
        match try_write(&mut file, bytes)? {
            0 if Instant::now() >= until => return Err(ErrorKind::WouldBlock.into()),
            0 => thread::sleep(RETRY),
            count => return Ok(count),
        }
    }
}

/// 0 if there is no room now.
fn try_write(file: &mut &File, bytes: &[u8]) -> io::Result<usize> {
    let pipe = HANDLE(file.as_raw_handle());
    let mut mode = NAMED_PIPE_MODE::default();
    // SAFETY: the handle and the pointers are valid.
    let set = |mode: NAMED_PIPE_MODE| unsafe {
        SetNamedPipeHandleState(pipe, Some(&mode), None, None).is_ok()
    };
    let is_pipe = unsafe {
        GetNamedPipeHandleStateW(pipe, Some(&mut mode), None, None, None, None).as_bool()
    };
    // A file or a console takes all.
    if !is_pipe || !set(mode | PIPE_NOWAIT) {
        return file.write(bytes);
    }
    // A pipe takes all of it or nothing.
    let mut length = bytes.len().min(4096);
    let written = loop {
        match file.write(&bytes[..length]) {
            Ok(0) if length > 1 => length /= 2,
            written => break written,
        }
    };
    set(mode);
    written
}
