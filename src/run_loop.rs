use std::cell::Cell;
use std::sync::mpsc::channel;
use std::time::Duration;

use anyhow::{Context, Result};
use block2::{Block, RcBlock};
use core_foundation::base::TCFType;
use core_foundation::runloop::{CFRunLoop, CFRunLoopMode, CFRunLoopRef, kCFRunLoopCommonModes};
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
