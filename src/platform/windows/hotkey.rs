//! Watches the keys through Raw Input, which also tells about those for other apps. It cannot hold back
//! a key, unlike a hook, and a RYM that is busy does not delay the typing of the user.

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::mpsc::channel;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_MENU,
    VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_SHIFT,
};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RAWKEYBOARD, RID_INPUT,
    RIDEV_INPUTSINK, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE, RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    PostThreadMessageW, RI_KEY_BREAK, RI_KEY_E0, RI_MOUSE_BUTTON_4_DOWN, RI_MOUSE_BUTTON_5_DOWN,
    RI_MOUSE_HWHEEL, RI_MOUSE_LEFT_BUTTON_DOWN, RI_MOUSE_MIDDLE_BUTTON_DOWN,
    RI_MOUSE_RIGHT_BUTTON_DOWN, RI_MOUSE_WHEEL, WM_INPUT, WM_QUIT,
};

use super::window::{self, Window};
use crate::platform::keys::KEYS;
use crate::shortcut::{Key, KeyEvent};

/// The mark of the keys that RYM presses itself.
pub(super) const OWN: u32 = 0x52594d;

/// Windows asks nobody.
pub fn ensure_access() -> Result<()> {
    Ok(())
}

/// Whether the system can hide the release of `key`. Windows hides every key while the window of a
/// program with more rights is in front.
pub fn can_miss(_: Key) -> bool {
    true
}

/// Asks Windows, so it also knows about a release that the listener did not see.
pub fn is_down(key: Key) -> bool {
    // SAFETY: it only returns a number. The highest bit means down.
    unsafe { GetAsyncKeyState(key.code.into()) < 0 }
}

/// The flags of the modifier keys that are down now.
pub(super) fn modifiers() -> u64 {
    let down = KEYS.into_iter().filter(|key| key.flag.is_some());
    let down = down.filter(|key| is_down(*key));
    down.fold(0, |all, key| all | key.flag.unwrap_or(0))
}

/// Watches the keyboards until dropped, also those that are connected later. It cannot change or hold
/// back a key. Windows tells only the latest listener of a process.
pub struct Listener {
    thread: Option<JoinHandle<()>>,
    /// Of the thread.
    id: u32,
}

impl Listener {
    /// Returns once the keyboard is being watched.
    pub fn start(on_key: impl Fn(KeyEvent, Instant) + Clone + Send + 'static) -> Result<Self> {
        let (ready_tx, ready) = channel();
        let thread =
            thread::Builder::new()
                .name("hotkey".to_owned())
                .spawn(move || match watch(on_key) {
                    Ok(_window) => {
                        // SAFETY: it only returns a number.
                        let _ = ready_tx.send(Ok(unsafe { GetCurrentThreadId() }));
                        window::run(|_| {});
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                    }
                })?;
        let started = ready.recv().context("the hotkey thread stopped")?;
        Ok(Self {
            id: started.context("cannot watch the keyboard")?,
            thread: Some(thread),
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // SAFETY: the thread has a queue for messages, because it has a window.
        let _ = unsafe { PostThreadMessageW(self.id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The keyboards and mice are watched while the window exists.
fn watch(on_key: impl Fn(KeyEvent, Instant) + 'static) -> windows::core::Result<Window> {
    const DESKTOP: u16 = 1;
    const MOUSE: u16 = 2;
    const KEYBOARD: u16 = 6;
    let keys = RefCell::new(Keys::default());
    let window = Window::new(move |message, _, input| {
        if message == WM_INPUT
            && let Some(input) = read(input)
        {
            let now = Instant::now();
            let event = keys.borrow_mut().on(&input, modifiers(), now);
            if let Some(event) = event {
                on_key(event, now);
            }
        }
        // Windows frees the input then.
        false
    })?;
    let device = |usage| RAWINPUTDEVICE {
        usUsagePage: DESKTOP,
        usUsage: usage,
        // Also while another app is in front.
        dwFlags: RIDEV_INPUTSINK,
        hwndTarget: window.handle(),
    };
    let devices = [device(KEYBOARD), device(MOUSE)];
    // SAFETY: the window lives.
    unsafe { RegisterRawInputDevices(&devices, size_of::<RAWINPUTDEVICE>() as u32)? };
    Ok(window)
}

enum Raw {
    Key(RAWKEYBOARD),
    /// The buttons and wheels that the mouse used.
    Mouse(u32),
}

fn read(input: LPARAM) -> Option<Raw> {
    let mut raw = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    let data: *mut c_void = (&raw mut raw).cast();
    let head = size_of::<RAWINPUTHEADER>() as u32;
    // SAFETY: the size is that of `raw`, and the kind says which part of it is there.
    unsafe {
        let input = HRAWINPUT(input.0 as *mut c_void);
        if GetRawInputData(input, RID_INPUT, Some(data), &mut size, head) == u32::MAX {
            return None;
        }
        match raw.header.dwType {
            kind if kind == RIM_TYPEKEYBOARD.0 => Some(Raw::Key(raw.data.keyboard)),
            kind if kind == RIM_TYPEMOUSE.0 => {
                let used = raw.data.mouse.Anonymous.Anonymous.usButtonFlags;
                Some(Raw::Mouse(used.into()))
            }
            _ => None,
        }
    }
}

/// What all keyboards and mice did so far.
#[derive(Default)]
struct Keys {
    /// The key that went down last, unless it came up, and when Windows last said so. No other repeats.
    last: Option<(u16, Instant)>,
    clicks: u32,
}

impl Keys {
    /// A key that stays down repeats at least this often. Its release can have been hidden, so after a
    /// longer time, it has gone down again.
    const REPEAT: Duration = Duration::from_secs(2);

    /// `modifiers` are the flags of those that are down now.
    fn on(&mut self, input: &Raw, modifiers: u64, now: Instant) -> Option<KeyEvent> {
        const CLICKS: u32 = RI_MOUSE_LEFT_BUTTON_DOWN
            | RI_MOUSE_RIGHT_BUTTON_DOWN
            | RI_MOUSE_MIDDLE_BUTTON_DOWN
            | RI_MOUSE_BUTTON_4_DOWN
            | RI_MOUSE_BUTTON_5_DOWN
            | RI_MOUSE_WHEEL
            | RI_MOUSE_HWHEEL;
        /// Part of a longer code, and no key.
        const NO_KEY: u16 = 0xff;
        let input = match input {
            Raw::Key(input) => input,
            Raw::Mouse(used) => {
                self.clicks = self.clicks.wrapping_add((used & CLICKS != 0).into());
                return None;
            }
        };
        if input.ExtraInformation == OWN || input.VKey == NO_KEY {
            return None;
        }
        let down = u32::from(input.Flags) & RI_KEY_BREAK == 0;
        let code = code(input);
        let was_down = self.last.take_if(|(last, _)| down || *last == code);
        if down {
            self.last = Some((code, now));
            if was_down.is_some_and(|(last, at)| last == code && now - at < Self::REPEAT) {
                return None;
            }
        }
        let clicks = self.clicks;
        match KEYS.into_iter().find(|key| key.code == code) {
            Some(key) if down => Some(KeyEvent::Down {
                key,
                alone: modifiers & !key.flag.unwrap_or(0) == 0,
                clicks,
            }),
            Some(key) => Some(KeyEvent::Up { key, clicks }),
            None if !down => None,
            None if code == VK_ESCAPE.0 => Some(KeyEvent::Escape),
            None => Some(KeyEvent::Other),
        }
    }
}

/// The virtual key code with the side. An app that presses Shift may not say which, and then it is the
/// code for both.
fn code(input: &RAWKEYBOARD) -> u16 {
    /// These keys have a fixed place on every keyboard.
    const LEFT_SHIFT: u16 = 0x2a;
    const RIGHT_SHIFT: u16 = 0x36;
    let right = u32::from(input.Flags) & RI_KEY_E0 != 0;
    let side = |left, right_key| if right { right_key } else { left };
    let code = match (input.VKey, input.MakeCode) {
        (key, LEFT_SHIFT) if key == VK_SHIFT.0 => VK_LSHIFT,
        (key, RIGHT_SHIFT) if key == VK_SHIFT.0 => VK_RSHIFT,
        (key, _) if key == VK_CONTROL.0 => side(VK_LCONTROL, VK_RCONTROL),
        (key, _) if key == VK_MENU.0 => side(VK_LMENU, VK_RMENU),
        (key, _) => return key,
    };
    code.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const UP: u32 = RI_KEY_BREAK;
    const E0: u32 = RI_KEY_E0;

    fn key(make: u16, code: u16, flags: u32) -> Raw {
        Raw::Key(RAWKEYBOARD {
            MakeCode: make,
            Flags: flags as u16,
            VKey: code,
            ..Default::default()
        })
    }

    fn down(name: &str, alone: bool, clicks: u32) -> Option<KeyEvent> {
        let key = name.parse().unwrap();
        Some(KeyEvent::Down { key, alone, clicks })
    }

    fn up(name: &str, clicks: u32) -> Option<KeyEvent> {
        let key = name.parse().unwrap();
        Some(KeyEvent::Up { key, clicks })
    }

    fn flag(name: &str) -> u64 {
        name.parse::<Key>().unwrap().flag.unwrap()
    }

    /// The codes are what Windows Server 2025 sends.
    #[test]
    fn events_name_the_key_and_its_side() {
        let (left, right) = (flag("Left Shift"), flag("Right Control"));
        for (make, code, flags, modifiers, expected) in [
            (0x1d, 0x11, E0, right, down("Right Control", true, 0)),
            (0x1d, 0x11, E0 | UP, 0, up("Right Control", 0)),
            (
                0x1d,
                0x11,
                E0,
                left | right,
                down("Right Control", false, 0),
            ),
            (0x1d, 0x11, 0, 0, down("Left Control", true, 0)),
            (0x2a, 0x10, 0, 0, down("Left Shift", true, 0)),
            (0x36, 0x10, 0, 0, down("Right Shift", true, 0)),
            (0x36, 0x10, UP, 0, up("Right Shift", 0)),
            (0x38, 0x12, E0, 0, down("Right Alt", true, 0)),
            (0x38, 0x12, 0, 0, down("Left Alt", true, 0)),
            (0x5b, 0x5b, E0, 0, down("Left Windows", true, 0)),
            // Sent by an app, with the code of the key alone.
            (0, 0x11, E0, 0, down("Right Control", true, 0)),
            (0, 0x7c, 0, 0, down("F13", true, 0)),
            (0, 0x7c, 0, right, down("F13", false, 0)),
            (0, 0x10, 0, 0, Some(KeyEvent::Other)),
            (0, 0x10, UP, 0, None),
            (0x01, 0x1b, 0, 0, Some(KeyEvent::Escape)),
            (0x01, 0x1b, UP, 0, None),
            (0x1e, 0x41, 0, 0, Some(KeyEvent::Other)),
            (0x1e, 0x41, UP, 0, None),
            // Comes with some keys when Num Lock is on.
            (0x2a, 0xff, E0, 0, None),
        ] {
            let event = Keys::default().on(&key(make, code, flags), modifiers, Instant::now());
            assert_eq!(event, expected, "{make:#x} {code:#x} {flags}");
        }
    }

    #[test]
    fn a_key_that_stays_down_goes_down_once() {
        let mut keys = Keys::default();
        let start = Instant::now();
        let mut on = |flags, ms| {
            let now = start + Duration::from_millis(ms);
            keys.on(&key(0x1d, 0x11, E0 | flags), 0, now)
        };
        let pressed = down("Right Control", true, 0);
        assert_eq!(on(0, 0), pressed);
        assert_eq!(on(0, 500), None);
        assert_eq!(on(0, 2400), None);
        assert_eq!(on(UP, 2450), up("Right Control", 0));
        assert_eq!(on(0, 2500), pressed);
        // Its release was hidden.
        assert_eq!(on(0, 9000), pressed);
    }

    #[test]
    fn clicks_and_wheels_are_counted_and_moves_and_own_keys_are_not() {
        let mut keys = Keys::default();
        let mut on = |input| keys.on(&input, 0, Instant::now());
        for used in [
            0,
            RI_MOUSE_LEFT_BUTTON_DOWN,
            RI_MOUSE_LEFT_BUTTON_DOWN << 1,
            RI_MOUSE_WHEEL,
        ] {
            assert_eq!(on(Raw::Mouse(used)), None);
        }
        let own = Raw::Key(RAWKEYBOARD {
            VKey: 0x56,
            ExtraInformation: OWN,
            ..Default::default()
        });
        assert_eq!(on(own), None);
        assert_eq!(on(key(0x1d, 0x11, E0)), down("Right Control", true, 2));
    }
}
