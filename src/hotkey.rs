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

use crate::run_loop;
use crate::session::Input;

const HOTKEY: CGKeyCode = KeyCode::RIGHT_OPTION;
/// `NX_DEVICERALTKEYMASK`: the generic Alternate flag also covers Left Option.
const RIGHT_OPTION_DOWN: u64 = 0x40;

unsafe extern "C" {
    fn CGRequestListenEventAccess() -> bool;
    fn CGEventSourceKeyState(state: CGEventSourceStateID, key: CGKeyCode) -> bool;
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

/// Watches the push-to-talk key until dropped.
pub struct Listener {
    run_loop: CFRunLoop,
    stopping: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    /// Returns once the key is being watched.
    pub fn start(on_input: impl Fn(Input, Instant) + Clone + Send + 'static) -> Result<Self> {
        ensure_access()?;
        let stopping = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready) = channel();
        let thread = {
            let stopping = stopping.clone();
            thread::spawn(move || match tap(on_input.clone()) {
                Ok(tap) => {
                    let _ = ready_tx.send(Ok(CFRunLoop::get_current()));
                    listen(&tap, &stopping, on_input);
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
fn tap(on_input: impl Fn(Input, Instant) + Send + 'static) -> Result<CGEventTap<'static>> {
    let own_pid = i64::from(std::process::id());
    let send = move |input| on_input(input, Instant::now());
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
                    send(if down { Input::Press } else { Input::Release });
                }
                _ => send(Input::OtherKey),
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

fn listen(tap: &CGEventTap, stopping: &AtomicBool, on_input: impl Fn(Input, Instant)) {
    loop {
        CFRunLoop::run_current();
        if stopping.load(Ordering::Relaxed) {
            return;
        }
        eprintln!("macOS paused the hotkey; resuming");
        tap.enable();
        let down =
            unsafe { CGEventSourceKeyState(CGEventSourceStateID::CombinedSessionState, HOTKEY) };
        if !down {
            on_input(Input::Release, Instant::now());
        }
    }
}
