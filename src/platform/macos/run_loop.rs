use std::cell::Cell;
use std::ffi::c_void;
use std::panic::resume_unwind;
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use block2::{Block, RcBlock};
use core_foundation::base::TCFType;
use core_foundation::runloop::{
    CFRunLoop, CFRunLoopMode, CFRunLoopRef, CFRunLoopTimer, CFRunLoopTimerRef,
    kCFRunLoopCommonModes, kCFRunLoopDefaultMode,
};
use objc2::MainThreadMarker;

use crate::engine::caught;

/// A host that waits for the engine on its main thread must not wait for ever.
const MAIN_THREAD_TIMEOUT: Duration = Duration::from_secs(2);

unsafe extern "C" {
    fn CFRunLoopPerformBlock(run_loop: CFRunLoopRef, mode: CFRunLoopMode, work: &Block<dyn Fn()>);
    fn CFRunLoopWakeUp(run_loop: CFRunLoopRef);
}

/// Runs `work` once on the thread that owns `run_loop`. Work queued before the loop runs is kept.
pub fn perform(run_loop: &CFRunLoop, work: impl FnOnce() + Send + 'static) {
    let work = Cell::new(Some(work));
    let block = RcBlock::new(move || {
        if let Some(work) = work.take() {
            work();
        }
    });
    let run_loop = run_loop.as_concrete_TypeRef();
    unsafe {
        CFRunLoopPerformBlock(run_loop, kCFRunLoopCommonModes, &block);
        CFRunLoopWakeUp(run_loop);
    }
}

/// Runs `work` on the main thread and waits for the result. From any other thread, the host must be
/// running the main run loop.
pub fn on_main_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    if MainThreadMarker::new().is_some() {
        return work();
    }
    let (tx, rx) = channel();
    perform(&CFRunLoop::get_main(), move || {
        let _ = tx.send(caught(work));
    });
    rx.recv_timeout(MAIN_THREAD_TIMEOUT)
        .context("the main thread is busy")?
}

/// Runs `work` while the engine can use the main thread. Call it there.
pub fn serve<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    /// However the work ends.
    struct Stop;
    impl Drop for Stop {
        fn drop(&mut self) {
            perform(&CFRunLoop::get_main(), || CFRunLoop::get_current().stop());
        }
    }
    let working = thread::spawn(move || {
        let _stop = Stop;
        work()
    });
    // A run loop returns at once when it has nothing to wait for, so give it a timer that never fires.
    extern "C" fn ignore(_: CFRunLoopTimerRef, _: *mut c_void) {}
    let never = CFRunLoopTimer::new(f64::MAX, 0.0, 0, 0, ignore, std::ptr::null_mut());
    CFRunLoop::get_current().add_timer(&never, unsafe { kCFRunLoopDefaultMode });
    CFRunLoop::run_current();
    working.join().unwrap_or_else(|panic| resume_unwind(panic))
}
