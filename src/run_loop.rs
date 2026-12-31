use std::cell::Cell;

use block2::{Block, RcBlock};
use core_foundation::base::TCFType;
use core_foundation::runloop::{CFRunLoop, CFRunLoopMode, CFRunLoopRef, kCFRunLoopCommonModes};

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
