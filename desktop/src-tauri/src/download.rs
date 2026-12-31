//! Downloads a file and keeps it only if its digest is right.

use std::ffi::{CStr, CString};
use std::fs::{self, File, Metadata};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Error, Result, anyhow, bail, ensure};
use objc2_foundation::{
    NSNumber, NSURL, NSURLResourceKey, NSURLVolumeAvailableCapacityForImportantUsageKey,
    NSURLVolumeAvailableCapacityKey,
};
use sha2::{Digest, Sha256};

/// The attribute of a file that RYM downloaded, with the SHA-256 of the download. It stays with the file in
/// a backup or a move. A file that takes its place does not have it.
const MARK: &CStr = c"io.github.odumpling.rym.download";

#[derive(Clone, Copy)]
pub struct Remote {
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

impl Remote {
    /// Whether RYM downloaded the file at `path`. Someone else can have written to it since then.
    pub fn is_at(&self, path: &Path) -> bool {
        let file = path.symlink_metadata();
        file.is_ok_and(|file| file.is_file() && file.len() == self.size)
            && mark(path).is_some_and(|mark| mark == self.sha256.as_bytes())
    }

    /// Whether the file has the content of the download. Reads all of it, which can take seconds.
    pub fn is_in(&self, file: &mut File) -> Result<bool> {
        let mut digest = Sha256::new();
        let mut buffer = vec![0; 1 << 20];
        loop {
            match file.read(&mut buffer)? {
                0 => return Ok(self.matches(digest)),
                length => digest.update(&buffer[..length]),
            }
        }
    }

    fn matches(&self, digest: Sha256) -> bool {
        let digest = digest.finalize();
        let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        digest == self.sha256
    }
}

/// A running download. Dropping it stops it. It ends with RYM too, because curl writes to a pipe.
pub struct Download {
    remote: Remote,
    body: ChildStdout,
    curl: Arc<Curl>,
}

struct Curl {
    process: Mutex<Child>,
    cancelled: AtomicBool,
}

pub struct Cancel(Arc<Curl>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Relaxed);
        let _ = self.0.process.lock().unwrap().kill();
    }
}

impl Download {
    pub fn start(remote: Remote) -> Result<(Self, Cancel)> {
        let mut process = Command::new("/usr/bin/curl")
            .arg("--disable") // ignore ~/.curlrc
            .args(["--silent", "--show-error", "--no-buffer"])
            .args(["--fail", "--location"])
            .args(["--connect-timeout", "20"])
            .args(["--speed-limit", "1000", "--speed-time", "30"])
            .arg(address(remote.url))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("cannot start the download")?;
        let body = process.stdout.take().context("curl has no output")?;
        let curl = Arc::new(Curl {
            process: Mutex::new(process),
            cancelled: AtomicBool::new(false),
        });
        let cancel = Cancel(curl.clone());
        Ok((Self { remote, body, curl }, cancel))
    }

    /// Puts the file at `path` once it is complete and verified. Until then, or if this fails, a
    /// file that is already there stays. `progress` gets the number of bytes so far. Returns false
    /// if the download was cancelled.
    pub fn save(mut self, path: &Path, progress: impl FnMut(u64)) -> Result<bool> {
        let partial = partial(path);
        let received = self.receive(&partial, progress);
        let saved = if self.curl.cancelled.load(Ordering::Relaxed) {
            Ok(false)
        } else {
            received.and_then(|()| Ok(fs::rename(&partial, path)?).map(|()| true))
        };
        if !matches!(saved, Ok(true)) {
            let _ = fs::remove_file(&partial);
        }
        saved
    }

    fn receive(&mut self, partial: &Path, mut progress: impl FnMut(u64)) -> Result<()> {
        const WRONG_FILE: &str = "the server sent a different file than expected";
        if let Some(folder) = partial.parent() {
            fs::create_dir_all(folder)?;
            if let Some(free) = free_space(folder)
                && free < self.remote.size
            {
                bail!(
                    "it needs {} of disk space, and {} are free",
                    size(self.remote.size),
                    size(free)
                );
            }
        }
        let mut file = File::create(partial)?;
        let mut digest = Sha256::new();
        let mut received = 0;
        let mut buffer = vec![0; 256 * 1024];
        loop {
            let chunk = match self.body.read(&mut buffer)? {
                0 => break,
                length => &buffer[..length],
            };
            received += chunk.len() as u64;
            ensure!(received <= self.remote.size, WRONG_FILE);
            digest.update(chunk);
            file.write_all(chunk).map_err(explain)?;
            progress(received);
        }
        self.curl.finished()?;
        ensure!(self.remote.matches(digest), WRONG_FILE);
        match set_mark(&file, self.remote.sha256) {
            // On such a disk, the file works, but counts as the user's.
            Err(error) if error.raw_os_error() == Some(libc::ENOTSUP) => {}
            marked => marked.map_err(explain)?,
        }
        file.sync_all().map_err(explain)
    }
}

fn explain(error: io::Error) -> Error {
    match error.kind() {
        ErrorKind::StorageFull => anyhow!("the disk is full"),
        _ => error.into(),
    }
}

fn set_mark(file: &File, sha256: &str) -> io::Result<()> {
    let (value, size) = (sha256.as_ptr().cast(), sha256.len());
    // SAFETY: the name ends with a zero, and `value` has `size` bytes.
    match unsafe { libc::fsetxattr(file.as_raw_fd(), MARK.as_ptr(), value, size, 0, 0) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Does not follow a link.
fn mark(path: &Path) -> Option<Vec<u8>> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut value = vec![0; 64];
    let (buffer, size) = (value.as_mut_ptr().cast(), value.len());
    let options = libc::XATTR_NOFOLLOW;
    // SAFETY: both strings end with a zero, and `buffer` has `size` bytes.
    let size = unsafe { libc::getxattr(path.as_ptr(), MARK.as_ptr(), buffer, size, 0, options) };
    value.truncate(usize::try_from(size).ok()?);
    Some(value)
}

/// Tells whether a path still has the same file, and whether someone wrote to it.
#[derive(PartialEq, Eq)]
pub struct Identity([i64; 5]);

impl Identity {
    pub fn new(file: &Metadata) -> Self {
        let (device, inode, size) = (file.dev() as i64, file.ino() as i64, file.size() as i64);
        Self([device, inode, size, file.mtime(), file.mtime_nsec()])
    }
}

impl Curl {
    fn finished(&self) -> Result<()> {
        let mut process = self.process.lock().unwrap();
        match process.wait()?.code() {
            Some(0) => Ok(()),
            Some(5..=7) => bail!("cannot reach the server; check your internet connection"),
            Some(22) => {
                let mut message = String::new();
                if let Some(mut stderr) = process.stderr.take() {
                    stderr.read_to_string(&mut message)?;
                }
                bail!("the server refused the download ({})", message.trim())
            }
            _ => bail!("the connection was lost"),
        }
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        let mut process = self.curl.process.lock().unwrap();
        let _ = process.kill();
        let _ = process.wait();
    }
}

/// The tests set `RYM_DOWNLOAD_URL` to a server on this Mac. What it sends has to pass the same checks.
fn address(url: &str) -> String {
    match std::env::var("RYM_DOWNLOAD_URL") {
        Ok(server) => url.replacen("https://huggingface.co", &server, 1),
        Err(_) => url.into(),
    }
}

/// Removes what a download left behind if RYM ended during it.
pub fn clean_up(path: &Path) {
    let _ = fs::remove_file(partial(path));
}

/// The space on the disk of `folder`, with what macOS frees by itself when it is needed. `None` if macOS
/// does not say.
fn free_space(folder: &Path) -> Option<u64> {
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

/// As Finder shows it.
pub fn size(bytes: u64) -> String {
    match bytes {
        1_000_000_000.. => format!("{:.2} GB", bytes as f64 / 1e9),
        _ => format!("{:.0} MB", bytes as f64 / 1e6),
    }
}

fn partial(path: &Path) -> PathBuf {
    path.with_added_extension("part")
}

#[cfg(test)]
pub mod tests {
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::mpsc::channel;
    use std::thread;

    use super::*;

    /// As if RYM had downloaded the file.
    pub fn pretend_download(path: &Path, remote: Remote) {
        set_mark(&File::open(path).unwrap(), remote.sha256).unwrap();
    }

    const BODY: &[u8] = b"a very small speech model";
    const SHA256: &str = "86a2b6962d7b1fa94d6bd30e8cac2e9180e7be344e3d793c9d85b97c96c70240";

    /// Answers one request with `response`, then keeps the connection open if `stall` is set.
    fn serve(status: &str, length: usize, body: &'static [u8], stall: bool) -> Remote {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model.bin", listener.local_addr().unwrap());
        let head = format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\n\r\n");
        thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut lines = BufReader::new(&stream).lines();
            while lines.next().is_some_and(|line| !line.unwrap().is_empty()) {}
            (&stream).write_all(head.as_bytes()).unwrap();
            (&stream).write_all(body).unwrap();
            if stall {
                // Ends when curl does.
                let _ = lines.next();
            }
        });
        Remote {
            url: url.leak(),
            size: BODY.len() as u64,
            sha256: SHA256,
        }
    }

    /// A folder with a file already at the destination.
    fn destination(test: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("rym-{test}-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("model.bin");
        fs::write(&path, "old").unwrap();
        path
    }

    fn only_file(path: &Path) -> Vec<u8> {
        let folder = path.parent().unwrap();
        assert_eq!(fs::read_dir(folder).unwrap().count(), 1, "leftover file");
        fs::read(path).unwrap()
    }

    #[test]
    fn replaces_the_file_only_with_the_expected_one() {
        let path = destination("download");
        let download = |remote| {
            let (download, _) = Download::start(remote).unwrap();
            download
                .save(&path, |_| {})
                .map_err(|error| error.to_string())
        };
        let damaged = b"a very small speech modem";
        let gone = TcpListener::bind("127.0.0.1:0").unwrap().local_addr();
        let gone = Remote {
            url: format!("http://{}/", gone.unwrap()).leak(),
            size: 1,
            sha256: SHA256,
        };
        for (remote, error) in [
            (serve("200 OK", 25, damaged, false), "different file"),
            (serve("200 OK", 24, &BODY[..24], false), "different file"),
            (
                serve("200 OK", 30, b"a much longer file than that.", false),
                "different file",
            ),
            (
                serve("200 OK", 25, &BODY[..9], false),
                "connection was lost",
            ),
            (
                serve("404 Not Found", 0, b"", false),
                "refused the download",
            ),
            (gone, "cannot reach the server"),
        ] {
            let message = download(remote).unwrap_err();
            assert!(message.contains(error), "{message}");
            assert_eq!(only_file(&path), b"old", "{error}");
        }
        assert_eq!(download(serve("200 OK", 25, BODY, false)), Ok(true));
        assert_eq!(only_file(&path), BODY);
        assert!(mark(&path).is_some_and(|mark| mark == SHA256.as_bytes()));
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    /// A disk of 8 MB. Dropping it ejects it.
    struct Disk(PathBuf);

    impl Disk {
        fn new() -> Self {
            let folder = std::env::temp_dir().join(format!("rym-disk-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(folder.join("mounted")).unwrap();
            let run = |arguments: &[&str]| {
                let hdiutil = Command::new("/usr/bin/hdiutil")
                    .args(arguments)
                    .current_dir(&folder)
                    .output()
                    .unwrap();
                assert!(hdiutil.status.success(), "{hdiutil:?}");
            };
            run(&["create", "-size", "8m", "-fs", "HFS+", "small.dmg"]);
            run(&["attach", "small.dmg", "-nobrowse", "-mountpoint", "mounted"]);
            Self(folder)
        }
    }

    impl Drop for Disk {
        fn drop(&mut self) {
            let _ = Command::new("/usr/bin/hdiutil")
                .args(["detach", "-force"])
                .arg(self.0.join("mounted"))
                .output();
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_full_disk_keeps_the_old_file() {
        let disk = Disk::new();
        let folder = disk.0.join("mounted/models");
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("model.bin");
        fs::write(&path, "old").unwrap();
        let body: &[u8] = vec![7; 6 << 20].leak();

        // Too large from the start, so nothing is written.
        let mut remote = serve("200 OK", body.len(), body, false);
        remote.size = 3_349_516_256;
        let (download, _) = Download::start(remote).unwrap();
        let mut progress = 0;
        let error = download.save(&path, |bytes| progress = bytes).unwrap_err();
        let error = error.to_string();
        assert!(
            error.starts_with("it needs 3.35 GB of disk space, and "),
            "{error}"
        );
        assert_eq!(progress, 0);
        assert_eq!(only_file(&path), b"old");

        // Something else takes the space during the download.
        let mut remote = serve("200 OK", body.len(), body, false);
        remote.size = body.len() as u64;
        let (download, _) = Download::start(remote).unwrap();
        let other = disk.0.join("mounted/other");
        let error = download.save(&path, |_| {
            if !other.exists() {
                fs::write(&other, vec![1; 4 << 20]).unwrap();
            }
        });
        assert_eq!(error.unwrap_err().to_string(), "the disk is full");
        assert_eq!(only_file(&path), b"old");
    }

    #[test]
    fn cancels_while_the_server_is_silent() {
        let path = destination("cancel");
        let (download, cancel) = Download::start(serve("200 OK", 25, &BODY[..9], true)).unwrap();
        let (progress, received) = channel();
        let saving = {
            let path = path.clone();
            thread::spawn(move || download.save(&path, |bytes| progress.send(bytes).unwrap()))
        };
        assert_eq!(received.recv().unwrap(), 9);
        cancel.cancel();
        assert!(!saving.join().unwrap().unwrap());
        assert_eq!(only_file(&path), b"old");
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
