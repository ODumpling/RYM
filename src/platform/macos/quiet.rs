//! Asks macOS what plays, and pauses it.

use std::ffi::c_void;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};

use crate::quiet::{NowPlaying, Player};

/// Uses the private framework behind the media keys, because macOS has no public way to pause other
/// apps.
struct SystemPlayer;

pub fn system_player() -> impl Player {
    SystemPlayer
}

/// Since macOS 15.4, only programs of Apple may ask what plays. `osascript` is one.
const ASK: &str = "
    ObjC.import('Foundation');
    $.NSBundle.bundleWithPath('/System/Library/PrivateFrameworks/MediaRemote.framework').load;
    const request = $.NSClassFromString('MRNowPlayingRequest');
    const app = ObjC.unwrap(request.localNowPlayingPlayerPath.client.bundleIdentifier);
    JSON.stringify(app ? { app, playing: Boolean(request.localIsPlaying) } : null);
";

/// It takes about 60 ms.
const ASK_LIMIT: Duration = Duration::from_secs(2);

impl Player for SystemPlayer {
    fn now_playing(&mut self) -> Result<Option<NowPlaying>> {
        let mut child = Command::new("/usr/bin/osascript")
            .args(["-l", "JavaScript", "-e", ASK])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("cannot start osascript")?;
        let started = Instant::now();
        while child.try_wait()?.is_none() {
            if started.elapsed() > ASK_LIMIT {
                let _ = child.kill();
                let _ = child.wait();
                bail!("macOS does not say what plays");
            }
            thread::sleep(Duration::from_millis(5));
        }
        let output = child.wait_with_output()?;
        ensure!(output.status.success(), "macOS does not say what plays");
        Ok(serde_json::from_slice(&output.stdout)?)
    }

    fn pause(&mut self) -> Result<()> {
        send(1)
    }

    fn play(&mut self) -> Result<()> {
        send(0)
    }
}

type SendCommand = unsafe extern "C" fn(command: u32, options: *const c_void) -> bool;

fn send(command: u32) -> Result<()> {
    static SEND: OnceLock<Option<SendCommand>> = OnceLock::new();
    let send = SEND.get_or_init(|| unsafe {
        let path = c"/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote";
        let framework = libc::dlopen(path.as_ptr(), libc::RTLD_LAZY);
        if framework.is_null() {
            return None;
        }
        let symbol = libc::dlsym(framework, c"MRMediaRemoteSendCommand".as_ptr());
        (!symbol.is_null()).then(|| std::mem::transmute::<*mut c_void, SendCommand>(symbol))
    });
    let send = send.context("this macOS has no media controls")?;
    ensure!(
        unsafe { send(command, std::ptr::null()) },
        "macOS refused the command"
    );
    Ok(())
}
