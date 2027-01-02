//! Watches the keys through the input devices of the kernel. Wayland tells an app only about the keys
//! that go to its own windows.

use std::collections::HashMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::thread::{self, JoinHandle};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use evdev::{Device, EventSummary, KeyCode};

use crate::platform::keys::KEYS;
use crate::shortcut::{Key, KeyEvent};

const DEVICES: &str = "/dev/input";

pub fn ensure_access() -> Result<()> {
    devices().map(drop)
}

/// Whether the system can hide the release of `key`. The kernel hides none.
pub fn can_miss(_: Key) -> bool {
    false
}

/// Asks the kernel, so it also knows about a release that the listener did not see.
pub fn is_down(key: Key) -> bool {
    let down = |device: &Device| {
        let keys = device.get_key_state();
        keys.is_ok_and(|keys| keys.contains(KeyCode(key.code)))
    };
    devices().is_ok_and(|devices| devices.values().any(down))
}

/// Every keyboard and mouse, or an error if there is no keyboard among them.
fn devices() -> Result<HashMap<PathBuf, Device>> {
    let (mut devices, mut denied) = (HashMap::new(), false);
    let files = fs::read_dir(DEVICES).with_context(|| format!("cannot read {DEVICES}"))?;
    for file in files {
        let path = file?.path();
        match open(&path) {
            Ok(Some(device)) => {
                devices.insert(path, device);
            }
            Err(error) => denied |= error.kind() == ErrorKind::PermissionDenied,
            Ok(None) => {}
        }
    }
    if !devices.values().any(is_keyboard) {
        if denied {
            bail!(
                "cannot watch the keyboard; allow it with `sudo usermod -aG input $USER`, then log \
                 out and in again. Every program that you run can then see what you type."
            );
        }
        bail!("there is no keyboard to watch");
    }
    Ok(devices)
}

fn is_keyboard(device: &Device) -> bool {
    let has = |code| {
        device
            .supported_keys()
            .is_some_and(|keys| keys.contains(code))
    };
    // Keyboards made of a few keys, such as a foot pedal, can have only a shortcut.
    has(KeyCode::KEY_ENTER) || KEYS.iter().any(|key| has(KeyCode(key.code)))
}

/// `None` if it is neither a keyboard nor a mouse.
fn open(path: &Path) -> io::Result<Option<Device>> {
    let name = path.file_name().and_then(|name| name.to_str());
    if !name.is_some_and(|name| name.starts_with("event")) {
        return Ok(None);
    }
    let device = Device::open(path)?;
    let keys = device.supported_keys();
    let is_mouse = keys.is_some_and(|keys| keys.contains(KeyCode::BTN_LEFT));
    if !is_mouse && !is_keyboard(&device) {
        return Ok(None);
    }
    device.set_nonblocking(true)?;
    // It works without this too, but would wake up for every move of the mouse.
    let _ = leave_out_moves(&device);
    Ok(Some(device))
}

/// Tells the kernel to send only keys and wheels.
fn leave_out_moves(device: &Device) -> io::Result<()> {
    /// `struct input_mask`
    #[repr(C)]
    struct Mask {
        kind: u32,
        size: u32,
        codes: u64,
    }
    const EVIOCSMASK: libc::Ioctl = 0x4010_4593_u32 as libc::Ioctl;
    const SYN_KEY_REL: [u8; 4] = 0b111_u32.to_le_bytes();
    /// `REL_HWHEEL` and `REL_WHEEL`.
    const WHEELS: [u8; 4] = (1_u32 << 6 | 1 << 8).to_le_bytes();
    // The mask of kind 0 is about the kinds themselves.
    for (kind, codes) in [(0, SYN_KEY_REL), (2, WHEELS)] {
        let mask = Mask {
            kind,
            size: codes.len() as u32,
            codes: codes.as_ptr() as u64,
        };
        // SAFETY: the kernel only reads the mask and the codes, which both outlive the call.
        if unsafe { libc::ioctl(device.as_raw_fd(), EVIOCSMASK, &mask) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Watches the keyboards until dropped, also those that are connected later. It cannot change or hold
/// back a key.
pub struct Listener {
    /// The thread ends when this is closed.
    stop: Option<io::PipeWriter>,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    /// Returns once the keyboard is being watched.
    pub fn start(on_key: impl Fn(KeyEvent, Instant) + Clone + Send + 'static) -> Result<Self> {
        let (stopped, stop) = io::pipe()?;
        let (ready_tx, ready) = channel();
        let thread = thread::Builder::new()
            .name("hotkey".to_owned())
            .spawn(move || {
                // Before the devices are listed, so that none is missed in between.
                let started = connections().and_then(|new| Ok((new, devices()?)));
                match started {
                    Ok((new, devices)) => {
                        let _ = ready_tx.send(Ok(()));
                        listen(&stopped, &new, devices, on_key);
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                    }
                }
            })?;
        ready.recv().context("the hotkey thread stopped")??;
        Ok(Self {
            stop: Some(stop),
            thread: Some(thread),
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Has something to read when a device is connected or its permissions change.
fn connections() -> Result<OwnedFd> {
    let directory = std::ffi::CString::new(DEVICES)?;
    // SAFETY: the new descriptor belongs to nobody else, and the name is valid.
    unsafe {
        let inotify = libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC);
        if inotify < 0 {
            return Err(io::Error::last_os_error()).context("cannot watch for keyboards");
        }
        let inotify = OwnedFd::from_raw_fd(inotify);
        // udev allows access a moment after the device appears.
        let changes = libc::IN_CREATE | libc::IN_ATTRIB;
        if libc::inotify_add_watch(inotify.as_raw_fd(), directory.as_ptr(), changes) < 0 {
            return Err(io::Error::last_os_error()).context("cannot watch for keyboards");
        }
        Ok(inotify)
    }
}

fn listen(
    stopped: &io::PipeReader,
    new: &OwnedFd,
    mut devices: HashMap<PathBuf, Device>,
    on_key: impl Fn(KeyEvent, Instant),
) {
    let mut keyboards = Keyboards::default();
    for (path, device) in &devices {
        keyboards.add(path, device);
    }
    loop {
        let paths: Vec<PathBuf> = devices.keys().cloned().collect();
        let fds = [stopped.as_fd(), new.as_fd()];
        let fds = fds.into_iter().chain(devices.values().map(AsFd::as_fd));
        let Some(ready) = wait(fds) else {
            return eprintln!("the hotkey stopped: {}", io::Error::last_os_error());
        };
        if ready[0] {
            return;
        }
        for (path, _) in paths.iter().zip(&ready[2..]).filter(|(_, ready)| **ready) {
            let Some(device) = devices.get_mut(path) else {
                continue;
            };
            let events = device
                .fetch_events()
                .map(|events| events.map(|event| event.destructure()).collect::<Vec<_>>());
            let events = match events {
                Ok(events) => events,
                Err(error) if error.kind() == ErrorKind::WouldBlock => continue,
                // It was disconnected, maybe with a key down.
                Err(_) => {
                    devices.remove(path);
                    keyboards.down.remove(path);
                    on_key(KeyEvent::Missed, Instant::now());
                    continue;
                }
            };
            let now = Instant::now();
            let events = events
                .into_iter()
                .filter_map(|event| keyboards.read(path, event));
            events.for_each(|event| on_key(event, now));
        }
        // After the loop, because a new device can have the path of one that is gone.
        if ready[1] {
            forget(new);
            // One that did not open now gets another event when it can be opened.
            for (path, device) in self::devices().unwrap_or_default() {
                devices.entry(path).or_insert_with_key(|path| {
                    keyboards.add(path, &device);
                    device
                });
            }
        }
    }
}

/// Waits until one of them has something to read or is closed, and says which. `None` on an error.
fn wait<'a>(fds: impl Iterator<Item = std::os::fd::BorrowedFd<'a>>) -> Option<Vec<bool>> {
    let poll = |fd: std::os::fd::BorrowedFd| libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let mut polls: Vec<_> = fds.map(poll).collect();
    loop {
        // SAFETY: the pointer and the length describe `polls`.
        let found = unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as libc::nfds_t, -1) };
        if found >= 0 {
            return Some(polls.iter().map(|poll| poll.revents != 0).collect());
        }
        if io::Error::last_os_error().kind() != ErrorKind::Interrupted {
            return None;
        }
    }
}

/// Reads all that waits. What it says does not matter.
fn forget(inotify: &OwnedFd) {
    let mut buffer = [0_u8; 4096];
    // SAFETY: the pointer and the length describe `buffer`.
    while unsafe {
        libc::read(
            inotify.as_raw_fd(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
        )
    } > 0
    {}
}

/// What all keyboards and mice did so far.
#[derive(Default)]
struct Keyboards {
    /// The modifier keys that are down on each, as their flags.
    down: HashMap<PathBuf, u64>,
    clicks: u32,
}

impl Keyboards {
    fn add(&mut self, path: &Path, device: &Device) {
        let Ok(keys) = device.get_key_state() else {
            return;
        };
        let down = KEYS.iter().filter(|key| keys.contains(KeyCode(key.code)));
        let flags = down
            .filter_map(|key| key.flag)
            .fold(0, |all, flag| all | flag);
        self.down.insert(path.to_owned(), flags);
    }

    fn read(&mut self, path: &Path, event: EventSummary) -> Option<KeyEvent> {
        match event {
            EventSummary::Key(_, KeyCode(code), value) => self.key(path, code, value),
            EventSummary::RelativeAxis(..) => {
                self.clicks = self.clicks.wrapping_add(1);
                None
            }
            _ => None,
        }
    }

    /// `value` is 0 for up, 1 for down and 2 for a repeat.
    fn key(&mut self, path: &Path, code: u16, value: i32) -> Option<KeyEvent> {
        /// Buttons of mice, gamepads, pens and touchpads. They have codes among those of the keys.
        const BUTTONS: std::ops::Range<u16> = 0x100..0x160;
        const MOUSE: std::ops::Range<u16> = 0x110..0x118;
        let down = match value {
            0 => false,
            1 => true,
            _ => return None,
        };
        if BUTTONS.contains(&code) {
            self.clicks = self
                .clicks
                .wrapping_add((down && MOUSE.contains(&code)).into());
            return None;
        }
        let key = KEYS.into_iter().find(|key| key.code == code);
        let own = key.and_then(|key| key.flag).unwrap_or(0);
        let here = self.down.entry(path.to_owned()).or_default();
        *here = if down { *here | own } else { *here & !own };
        let others = self.down.values().fold(0, |all, flags| all | flags) & !own;
        let clicks = self.clicks;
        match key {
            Some(key) if down => Some(KeyEvent::Down {
                key,
                alone: others == 0,
                clicks,
            }),
            Some(key) => Some(KeyEvent::Up { key, clicks }),
            None if !down => None,
            None if code == KeyCode::KEY_ESC.0 => Some(KeyEvent::Escape),
            None => Some(KeyEvent::Other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the keyboards `a` and `b` say about these keys.
    fn read(events: &[(&str, u16, i32)]) -> Vec<Option<KeyEvent>> {
        let mut keyboards = Keyboards::default();
        let read = |&(keyboard, code, value): &_| keyboards.key(Path::new(keyboard), code, value);
        events.iter().map(read).collect()
    }

    fn down(name: &str, alone: bool, clicks: u32) -> Option<KeyEvent> {
        let key = name.parse().unwrap();
        Some(KeyEvent::Down { key, alone, clicks })
    }

    fn up(name: &str, clicks: u32) -> Option<KeyEvent> {
        let key = name.parse().unwrap();
        Some(KeyEvent::Up { key, clicks })
    }

    #[test]
    fn events_name_the_key_and_its_side() {
        let events = read(&[("a", 97, 1), ("a", 97, 2), ("a", 97, 0), ("a", 29, 1)]);
        let right = "Right Control";
        let expected = [
            down(right, true, 0),
            None,
            up(right, 0),
            down("Left Control", true, 0),
        ];
        assert_eq!(events, expected);
        let events = read(&[
            ("a", 1, 1),
            ("a", 1, 0),
            ("a", 30, 1),
            ("a", 30, 0),
            ("a", 183, 1),
        ]);
        let expected = [
            Some(KeyEvent::Escape),
            None,
            Some(KeyEvent::Other),
            None,
            down("F13", true, 0),
        ];
        assert_eq!(events, expected);
    }

    #[test]
    fn a_modifier_on_another_keyboard_counts() {
        let events = read(&[
            ("a", 42, 1),
            ("b", 97, 1),
            ("a", 42, 0),
            ("b", 97, 0),
            ("b", 97, 1),
        ]);
        let (shift, control) = ("Left Shift", "Right Control");
        let expected = [
            down(shift, true, 0),
            down(control, false, 0),
            up(shift, 0),
            up(control, 0),
            down(control, true, 0),
        ];
        assert_eq!(events, expected);
    }

    #[test]
    fn a_click_is_counted_and_a_touch_is_not() {
        // BTN_TOUCH, then BTN_LEFT.
        let events = read(&[
            ("a", 97, 1),
            ("b", 0x14a, 1),
            ("b", 0x110, 1),
            ("b", 0x110, 0),
            ("a", 97, 0),
        ]);
        let control = "Right Control";
        assert_eq!(
            events,
            [down(control, true, 0), None, None, None, up(control, 1)]
        );
    }
}
