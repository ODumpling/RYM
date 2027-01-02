//! Pastes through the clipboard, and gives back what was on it.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use windows::Win32::System::Ole::CF_HDROP;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MapVirtualKeyExW, SendInput, VK_CONTROL, VK_V,
};

use super::clipboard::{self, Clipboard, Offered, TEXT};
use super::hotkey::{self, OWN};
use super::window::pump;
use crate::context::Unavailable;
use crate::paste::{Delivery, Skipped};
use crate::platform::target::Target;

/// How long an app has to read the text before the old clipboard returns.
const LOAN: Duration = Duration::from_secs(2);
/// A clipboard manager reads whatever is new at once.
const SETTLED: Duration = Duration::from_millis(100);
/// Some apps read more than once for one paste, and Windows tells only about the first time.
const MORE: Duration = Duration::from_millis(300);
/// For the user to let go of the keys.
const RELEASE: Duration = Duration::from_secs(1);
const POLL: Duration = Duration::from_millis(5);

/// Picks the focused control as the destination. The result pastes there, and blocks its thread for
/// up to `LOAN`.
pub fn aim() -> impl FnOnce(&str) -> Result<Delivery> + Send {
    let target = Target::current();
    move |text| deliver(text, target)
}

fn deliver(text: &str, target: Option<Target>) -> Result<Delivery> {
    ensure!(!text.is_empty(), "no text to paste");
    let _loan = clipboard();
    let Some(target) = target else {
        return Ok(Delivery::Skipped(Skipped::FocusChanged));
    };
    if let Err(reason) = target.check() {
        return Ok(Delivery::Skipped(reason));
    }
    let (ours, old) = Offered::new(text)?;
    let delivery = send(&target, &ours);
    ours.give_back(&old)
        .context("cannot restore the clipboard")?;
    delivery
}

/// Sends the paste shortcut and waits until an app takes the text.
fn send(target: &Target, ours: &Offered) -> Result<Delivery> {
    pump(SETTLED);
    if ours.reads() > 0 {
        // Else nobody could tell when the app reads it.
        ours.offer_again()?;
        pump(SETTLED);
    }
    // With another one down, this would be another shortcut.
    let started = Instant::now();
    while hotkey::modifiers() != 0 {
        ensure!(
            started.elapsed() < RELEASE,
            "a key such as Shift or Control is still down"
        );
        pump(POLL);
    }
    if let Err(reason) = target.check() {
        return Ok(Delivery::Skipped(reason));
    }
    ensure!(
        !ours.is_replaced(),
        "the clipboard changed just before the paste"
    );
    let before = ours.reads();
    press_paste(target)?;
    let deadline = Instant::now() + LOAN;
    while Instant::now() < deadline {
        pump(POLL);
        if ours.reads() > before {
            pump(MORE);
            return Ok(Delivery::Confirmed);
        }
    }
    Ok(Delivery::Unconfirmed)
}

/// Control and V, with the place of each key on the keyboard too, which a remote desktop passes on.
fn press_paste(target: &Target) -> Result<()> {
    // SAFETY: it only returns a number.
    let layout = unsafe { GetKeyboardLayout(target.thread()) };
    let event = |(key, flags)| {
        let key: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY = key;
        // SAFETY: as above.
        let place = unsafe { MapVirtualKeyExW(key.0.into(), MAPVK_VK_TO_VSC, Some(layout)) };
        let pressed = KEYBDINPUT {
            wVk: key,
            wScan: place as u16,
            dwFlags: flags,
            time: 0,
            dwExtraInfo: OWN as usize,
        };
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: pressed },
        }
    };
    const DOWN: KEYBD_EVENT_FLAGS = KEYBD_EVENT_FLAGS(0);
    let events = [
        (VK_CONTROL, DOWN),
        (VK_V, DOWN),
        (VK_V, KEYEVENTF_KEYUP),
        (VK_CONTROL, KEYEVENTF_KEYUP),
    ];
    let events = events.map(event);
    // SAFETY: the size is that of each event.
    let sent = unsafe { SendInput(&events, size_of::<INPUT>() as i32) };
    ensure!(
        sent as usize == events.len(),
        "cannot send the paste shortcut"
    );
    Ok(())
}

/// Windows asks nobody.
pub fn ensure_access() -> Result<()> {
    Ok(())
}

/// Held while the clipboard has a text of ours, so that no other take reads that as the user's.
fn clipboard() -> MutexGuard<'static, ()> {
    static LOAN: Mutex<()> = Mutex::new(());
    LOAN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The text that the user copied last, unless its app marked it as private, as password managers do.
pub(crate) fn copied_text() -> Result<String, Unavailable> {
    let _no_loan = clipboard();
    let clipboard = Clipboard::open().map_err(|_| Unavailable::NoAnswer)?;
    let formats = clipboard.formats();
    if formats.is_empty() {
        return Err(Unavailable::Empty);
    }
    if clipboard.is_private() {
        return Err(Unavailable::Protected);
    }
    let has = |format: u32| formats.contains(&format);
    // Some apps add the names of the files as text.
    if has(CF_HDROP.0.into()) || !has(TEXT) {
        return Err(Unavailable::NotText);
    }
    clipboard.text().ok_or(Unavailable::NoAnswer)
}

/// Puts `text` on the clipboard for the user.
pub fn copy(text: &str) -> Result<()> {
    clipboard::copy(text)
}
