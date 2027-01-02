use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::thread::{self, JoinHandle};
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};
use core_foundation::runloop::{CFRunLoop, kCFRunLoopCommonModes};
use core_graphics::event::{
    CGEventTap, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventType, CGKeyCode,
    CallbackResult, EventField, KeyCode,
};
use core_graphics::event_source::CGEventSourceStateID;

use crate::platform::keys::{FN_DOWN, KEYS};
use crate::platform::run_loop;
use crate::shortcut::{Key, KeyEvent};

const SESSION: CGEventSourceStateID = CGEventSourceStateID::CombinedSessionState;

unsafe extern "C" {
    fn CGRequestListenEventAccess() -> bool;
    fn CGEventSourceKeyState(state: CGEventSourceStateID, key: CGKeyCode) -> bool;
    fn CGEventSourceFlagsState(state: CGEventSourceStateID) -> u64;
    fn CGEventSourceCounterForEventType(state: CGEventSourceStateID, kind: CGEventType) -> u32;
}

pub fn ensure_access() -> Result<()> {
    if !unsafe { CGRequestListenEventAccess() } {
        bail!(
            "cannot watch the keyboard; allow the app that launched rym in \
             System Settings > Privacy & Security > Input Monitoring, then restart it"
        );
    }
    Ok(())
}

/// Whether macOS can hide the release of `key` from a working tap. A password field hides every key
/// but the modifier keys.
pub fn can_miss(key: Key) -> bool {
    key.flag.is_none()
}

/// Asks macOS, so it also knows about a release that the tap did not see. For a modifier key it can
/// be wrong: any app that posts an event without flags makes the key look up until its next event.
pub fn is_down(key: Key) -> bool {
    match key.flag {
        // `CGEventSourceKeyState` always says that Right Option, Right Command, Right Shift and
        // Right Control are up.
        Some(flag) => unsafe { CGEventSourceFlagsState(SESSION) & flag != 0 },
        None => unsafe { CGEventSourceKeyState(SESSION, key.code) },
    }
}

/// Watches the keyboard until dropped. It cannot change or hold back a key.
pub struct Listener {
    run_loop: CFRunLoop,
    stopping: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    /// Returns once the keyboard is being watched.
    pub fn start(on_key: impl Fn(KeyEvent, Instant) + Clone + Send + 'static) -> Result<Self> {
        ensure_access()?;
        let stopping = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready) = channel();
        let thread = {
            let stopping = stopping.clone();
            thread::spawn(move || match tap(on_key.clone()) {
                Ok(tap) => {
                    let _ = ready_tx.send(Ok(CFRunLoop::get_current()));
                    listen(&tap, &stopping, on_key);
                }
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                }
            })
        };
        let run_loop = ready.recv().context("the hotkey thread stopped")??;
        Ok(Self {
            run_loop,
            stopping,
            thread: Some(thread),
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        run_loop::perform(&self.run_loop, || CFRunLoop::get_current().stop());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// An enabled tap on the current thread's run loop.
fn tap(on_key: impl Fn(KeyEvent, Instant) + Send + 'static) -> Result<CGEventTap<'static>> {
    let own_pid = i64::from(std::process::id());
    let tap = CGEventTap::new(
        CGEventTapLocation::Session,
        CGEventTapPlacement::HeadInsertEventTap,
        CGEventTapOptions::ListenOnly,
        vec![
            CGEventType::KeyDown,
            CGEventType::KeyUp,
            CGEventType::FlagsChanged,
        ],
        move |_, kind, event| {
            let field = |field| event.get_integer_value_field(field);
            match kind {
                CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput => {
                    CFRunLoop::get_current().stop();
                }
                _ if field(EventField::EVENT_SOURCE_UNIX_PROCESS_ID) == own_pid => {}
                _ if field(EventField::KEYBOARD_EVENT_AUTOREPEAT) != 0 => {}
                _ => {
                    let code = field(EventField::KEYBOARD_EVENT_KEYCODE);
                    if let Some(event) = read(kind, code, event.get_flags().bits(), clicks()) {
                        on_key(event, Instant::now());
                    }
                }
            }
            CallbackResult::Keep
        },
    )
    .map_err(|()| anyhow!("macOS refused the keyboard event tap"))?;
    let source = tap
        .mach_port()
        .create_runloop_source(0)
        .map_err(|()| anyhow!("cannot attach the keyboard event tap"))?;
    CFRunLoop::get_current().add_source(&source, unsafe { kCFRunLoopCommonModes });
    tap.enable();
    Ok(tap)
}

/// The flag for either side of a modifier key, and the flags for each side.
const SIDES: [(u64, u64); 4] = [
    (0x4_0000, 0x1 | 0x2000),
    (0x2_0000, 0x2 | 0x4),
    (0x10_0000, 0x8 | 0x10),
    (0x8_0000, 0x20 | 0x40),
];

fn read(kind: CGEventType, code: i64, flags: u64, clicks: u32) -> Option<KeyEvent> {
    let key = KEYS.into_iter().find(|key| i64::from(key.code) == code);
    let own = key.and_then(|key| key.flag);
    // Some apps post a modifier key without its side. That does not tell whether this key or the
    // other side is down, so it must not start a take.
    let unclear = |(either, sides)| flags & either != 0 && flags & sides == 0;
    if own.is_some_and(|own| SIDES.iter().any(|&(e, s)| s & own != 0 && unclear((e, s)))) {
        return Some(KeyEvent::Other);
    }
    let others = KEYS
        .iter()
        // macOS sets the Fn flag on every function key.
        .filter(|other| other.flag != Some(FN_DOWN) || own.is_some())
        .filter(|other| Some(**other) != key)
        .filter_map(|other| other.flag)
        .fold(0, |all, flag| all | flag);
    let alone = flags & others == 0 && !SIDES.into_iter().any(unclear);
    let down = match own {
        Some(own) => flags & own != 0,
        None => !matches!(kind, CGEventType::KeyUp),
    };
    Some(match key {
        Some(key) if down => KeyEvent::Down { key, alone, clicks },
        Some(key) => KeyEvent::Up { key, clicks },
        None if !down => return None,
        None if code == i64::from(KeyCode::ESCAPE) => KeyEvent::Escape,
        None => KeyEvent::Other,
    })
}

fn clicks() -> u32 {
    [
        CGEventType::LeftMouseDown,
        CGEventType::RightMouseDown,
        CGEventType::OtherMouseDown,
        CGEventType::ScrollWheel,
    ]
    .into_iter()
    .map(|kind| unsafe { CGEventSourceCounterForEventType(SESSION, kind) })
    .fold(0, u32::wrapping_add)
}

fn listen(tap: &CGEventTap, stopping: &AtomicBool, on_key: impl Fn(KeyEvent, Instant)) {
    loop {
        CFRunLoop::run_current();
        if stopping.load(Ordering::Relaxed) {
            return;
        }
        eprintln!("macOS paused the hotkey; resuming");
        tap.enable();
        on_key(KeyEvent::Missed, Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use CGEventType::{FlagsChanged, KeyDown, KeyUp};

    fn key(name: &str) -> Key {
        name.parse().unwrap()
    }

    fn down(name: &str, alone: bool) -> Option<KeyEvent> {
        let key = key(name);
        Some(KeyEvent::Down {
            key,
            alone,
            clicks: 7,
        })
    }

    fn up(name: &str) -> Option<KeyEvent> {
        let key = key(name);
        Some(KeyEvent::Up { key, clicks: 7 })
    }

    /// The flags are what macOS 26 sends.
    #[test]
    fn events_name_the_key_and_its_side() {
        for (kind, code, flags, expected) in [
            (FlagsChanged, 61, 0x8_0140, down("Right Option", true)),
            (FlagsChanged, 61, 0x100, up("Right Option")),
            // Left Option is still down.
            (FlagsChanged, 61, 0x8_0120, up("Right Option")),
            (FlagsChanged, 58, 0x8_0160, down("Left Option", false)),
            (FlagsChanged, 54, 0x12_0112, down("Right Command", false)),
            (FlagsChanged, 63, 0x80_0100, down("Fn", true)),
            (FlagsChanged, 63, 0x100, up("Fn")),
            // Without a side.
            (FlagsChanged, 56, 0xa_0040, Some(KeyEvent::Other)),
            (FlagsChanged, 60, 0x2_0000, Some(KeyEvent::Other)),
            (FlagsChanged, 60, 0x100, up("Right Shift")),
            (FlagsChanged, 54, 0x12_0010, down("Right Command", false)),
            (KeyDown, 105, 0x82_0000, down("F13", false)),
            (FlagsChanged, 61, 0x88_0140, down("Right Option", false)),
            (KeyDown, 105, 0x80_0100, down("F13", true)),
            (KeyDown, 105, 0x84_0101, down("F13", false)),
            (KeyUp, 105, 0x80_0100, up("F13")),
            (KeyDown, 53, 0x100, Some(KeyEvent::Escape)),
            (KeyDown, 53, 0x2_0102, Some(KeyEvent::Escape)),
            (KeyUp, 53, 0x100, None),
            (KeyDown, 0, 0x100, Some(KeyEvent::Other)),
            (KeyUp, 0, 0x100, None),
            // Caps Lock.
            (FlagsChanged, 57, 0x1_0100, Some(KeyEvent::Other)),
        ] {
            assert_eq!(read(kind, code, flags, 7), expected, "{code} {flags:#x}");
        }
    }
}
