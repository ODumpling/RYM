//! The socket on Windows, which has those of Unix since version 1803.

use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, AsRawSocket};
use std::path::Path;

pub use uds_windows::{UnixListener, UnixStream};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Networking::WinSock::{
    POLLIN, SIO_AF_UNIX_GETPEERPID, SOCKET, WSAIoctl, WSAPOLLFD, WSAPoll,
};
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
use windows::Win32::Security::{
    EqualSid, GetTokenInformation, PSID, SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, GetFileInformationByHandle,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// The system has a small limit.
pub fn check_length(path: &Path) -> io::Result<()> {
    /// With a zero at the end, in UTF-8.
    const LIMIT: usize = 108;
    if path.as_os_str().as_encoded_bytes().len() >= LIMIT {
        return Err(super::too_long());
    }
    Ok(())
}

/// Makes the folder and locks it. The system releases the lock if the app crashes. The folder is as
/// private as the one that it is in, which is in the profile of the user.
pub fn claim(folder: &Path) -> io::Result<File> {
    DirBuilder::new().recursive(true).create(folder)?;
    // It could lead anywhere.
    if fs::symlink_metadata(folder)?.is_symlink() {
        return Err(io::Error::new(
            ErrorKind::NotADirectory,
            "the folder of the socket is a link",
        ));
    }
    // A folder itself cannot be locked.
    let file = File::create(folder.join("lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(super::in_use()),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// Call it with the folder claimed. Then a socket that is there is one that a crash left.
pub fn listen(path: &Path) -> io::Result<UnixListener> {
    let is_socket = |file: &fs::Metadata| {
        let is_special = file.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0;
        is_special && !file.is_symlink() && !file.is_dir()
    };
    match fs::symlink_metadata(path) {
        Ok(file) if is_socket(&file) => fs::remove_file(path)?,
        Ok(_) => return Err(super::in_the_way()),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let listener = UnixListener::bind(path)?;
    // A client can be gone between `wait` and `accept`.
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// Tells a file from one that takes its place later. Windows gives that one the same time.
pub type Identity = (u32, u32, u32);

pub fn identity(path: &Path) -> io::Result<Identity> {
    let flags = FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS;
    let file = OpenOptions::new()
        .access_mode(0)
        .custom_flags(flags.0)
        .open(path)?;
    let mut about = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle and the pointer are valid.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut about)? };
    Ok((
        about.dwVolumeSerialNumber,
        about.nFileIndexHigh,
        about.nFileIndexLow,
    ))
}

/// Windows refuses at once if too many others wait.
pub fn connect(path: &Path) -> io::Result<UnixStream> {
    check_length(path)?;
    UnixStream::connect(path)
}

/// Waits for a client. `false` once the other end of `stop` is closed.
pub fn wait(listener: &UnixListener, stop: &UnixStream) -> bool {
    let poll = |socket| WSAPOLLFD {
        fd: SOCKET(socket as usize),
        events: POLLIN,
        revents: Default::default(),
    };
    let mut sockets = [poll(listener.as_raw_socket()), poll(stop.as_raw_socket())];
    // SAFETY: the pointer and the length describe `sockets`.
    unsafe { WSAPoll(sockets.as_mut_ptr(), sockets.len() as u32, -1) };
    sockets[1].revents == Default::default()
}

pub fn same_user(stream: &UnixStream) -> bool {
    let own = || user(unsafe { GetCurrentProcessId() });
    let users = own().and_then(|own| Ok((own, user(peer(stream)?)?)));
    users.is_ok_and(|(own, peer)| own.is(&peer))
}

/// The process on the other side.
fn peer(stream: &UnixStream) -> io::Result<u32> {
    let (mut process, mut size) = (0_u32, 0);
    // SAFETY: the pointers are valid, and the size is that of `process`.
    let result = unsafe {
        WSAIoctl(
            SOCKET(stream.as_raw_socket() as usize),
            SIO_AF_UNIX_GETPEERPID,
            None,
            0,
            Some((&raw mut process).cast()),
            size_of_val(&process) as u32,
            &mut size,
            None,
            None,
        )
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(process)
}

/// A `TOKEN_USER` and the ID that it points to.
#[repr(C, align(8))]
struct User([u8; size_of::<TOKEN_USER>() + SECURITY_MAX_SID_SIZE as usize]);

impl User {
    fn is(&self, other: &Self) -> bool {
        // SAFETY: Windows wrote both, and they have not moved out of their boxes since.
        unsafe { EqualSid(self.id(), other.id()).is_ok() }
    }

    fn id(&self) -> PSID {
        // SAFETY: as above.
        unsafe { (*self.0.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }
}

/// Who runs a process. Fails for a program with more rights than this one.
fn user(process: u32) -> io::Result<Box<User>> {
    let mut user = Box::new(User([0; _]));
    let (mut token, mut size) = (HANDLE::default(), 0);
    // SAFETY: the pointers are valid, and the size is that of `user`.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process)?;
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        let _ = CloseHandle(process);
        opened?;
        let (data, room) = (user.0.as_mut_ptr().cast(), user.0.len() as u32);
        let read = GetTokenInformation(token, TokenUser, Some(data), room, &mut size);
        let _ = CloseHandle(token);
        read?;
    }
    Ok(user)
}

/// Fills `bytes` with what nobody can guess.
pub fn random(bytes: &mut [u8]) -> io::Result<()> {
    // SAFETY: it gets a valid slice.
    unsafe { BCryptGenRandom(None, bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG).ok()? };
    Ok(())
}

#[cfg(test)]
mod tests {
    use windows::Win32::Security::{CreateWellKnownSid, WinLocalSystemSid};

    use super::*;

    #[test]
    fn knows_the_user_on_the_other_side() {
        let (one, _other) = UnixStream::pair().unwrap();
        assert_eq!(peer(&one).unwrap(), std::process::id());
        assert!(same_user(&one));

        let mut system = [0_u64; 9];
        let mut size = size_of_val(&system) as u32;
        let id = PSID(system.as_mut_ptr().cast());
        let own = user(std::process::id()).unwrap();
        unsafe {
            CreateWellKnownSid(WinLocalSystemSid, None, Some(id), &mut size).unwrap();
            assert!(EqualSid(own.id(), id).is_err());
        }
    }
}
