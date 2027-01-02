use std::io::PipeWriter;
pub use std::os::windows::fs::symlink_dir as link_folder;
use std::os::windows::io::{AsRawHandle, AsRawSocket};
use std::path::{Path, PathBuf};
use std::process::Child;

pub use uds_windows::{UnixListener, UnixStream};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Networking::WinSock::{SOCKET, listen};
use windows::Win32::System::Pipes::{
    GetNamedPipeHandleStateW, NAMED_PIPE_MODE, PIPE_NOWAIT, PIPE_WAIT, SetNamedPipeHandleState,
};

/// Without the zero at its end.
pub const LONGEST_PATH: usize = 107;

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtSuspendProcess(process: HANDLE) -> i32;
    fn NtResumeProcess(process: HANDLE) -> i32;
}

pub fn temporary() -> PathBuf {
    std::env::temp_dir()
}

pub fn freeze(child: &Child) {
    assert_eq!(
        unsafe { NtSuspendProcess(HANDLE(child.as_raw_handle())) },
        0
    );
}

pub fn thaw(child: &Child) {
    assert_eq!(unsafe { NtResumeProcess(HANDLE(child.as_raw_handle())) }, 0);
}

pub fn set_waiting(writer: &PipeWriter, waits: bool) {
    let mode = if waits { PIPE_WAIT } else { PIPE_NOWAIT };
    let pipe = HANDLE(writer.as_raw_handle());
    unsafe { SetNamedPipeHandleState(pipe, Some(&mode), None, None).unwrap() };
}

pub fn is_waiting(writer: &PipeWriter) -> bool {
    let pipe = HANDLE(writer.as_raw_handle());
    let mut mode = NAMED_PIPE_MODE::default();
    let known = unsafe { GetNamedPipeHandleStateW(pipe, Some(&mut mode), None, None, None, None) };
    assert!(known.as_bool());
    !mode.contains(PIPE_NOWAIT)
}

/// Lets only one client wait.
pub fn shorten_queue(listener: &UnixListener) {
    let socket = SOCKET(listener.as_raw_socket() as usize);
    assert_eq!(unsafe { listen(socket, 1) }, 0);
}

/// On Windows, a folder is as private as the one that it is in.
pub fn open_to_others(_: &Path) {}

pub fn assert_private(_: &Path, _: &Path) {}
