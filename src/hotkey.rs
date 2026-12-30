use std::sync::mpsc::Sender;
use std::time::Instant;

use anyhow::{Result, anyhow, bail};
use core_foundation::runloop::{CFRunLoop, kCFRunLoopCommonModes};
use core_graphics::event::{
    CGEventTap, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventType, CGKeyCode,
    CallbackResult, EventField, KeyCode,
};
use core_graphics::event_source::CGEventSourceStateID;

use crate::session::Event;

const HOTKEY: CGKeyCode = KeyCode::RIGHT_OPTION;
/// `NX_DEVICERALTKEYMASK`: the generic Alternate flag also covers Left Option.
const RIGHT_OPTION_DOWN: u64 = 0x40;

unsafe extern "C" {
    fn CGRequestListenEventAccess() -> bool;
    fn CGEventSourceKeyState(state: CGEventSourceStateID, key: CGKeyCode) -> bool;
}

/// Sends hotkey events to `events` until the receiver is gone.
pub fn listen(events: Sender<(Event, Instant)>) -> Result<()> {
    if !unsafe { CGRequestListenEventAccess() } {
        bail!(
            "cannot watch the keyboard; allow the app that launched rym in \
             System Settings > Privacy & Security > Input Monitoring, then restart it"
        );
    }
    let sender = events.clone();
    let send = move |event| {
        if sender.send((event, Instant::now())).is_err() {
            CFRunLoop::get_current().stop();
        }
    };
    let own_pid = i64::from(std::process::id());
    let tap = CGEventTap::new(
        CGEventTapLocation::Session,
        CGEventTapPlacement::HeadInsertEventTap,
        CGEventTapOptions::ListenOnly,
        vec![CGEventType::KeyDown, CGEventType::FlagsChanged],
        move |_, kind, event| {
            let key = || event.get_integer_value_field(EventField::KEYBOARD_EVENT_KEYCODE);
            match kind {
                CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput => {
                    CFRunLoop::get_current().stop();
                }
                _ if event.get_integer_value_field(EventField::EVENT_SOURCE_UNIX_PROCESS_ID)
                    == own_pid => {}
                CGEventType::FlagsChanged if key() == i64::from(HOTKEY) => {
                    let down = event.get_flags().bits() & RIGHT_OPTION_DOWN != 0;
                    send(if down { Event::Press } else { Event::Release });
                }
                _ => send(Event::OtherKey),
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
    eprintln!("ready: hold Right Option to dictate");
    loop {
        CFRunLoop::run_current();
        eprintln!("macOS paused the hotkey; resuming");
        tap.enable();
        let down =
            unsafe { CGEventSourceKeyState(CGEventSourceStateID::CombinedSessionState, HOTKEY) };
        if !down && events.send((Event::Release, Instant::now())).is_err() {
            return Ok(());
        }
    }
}
