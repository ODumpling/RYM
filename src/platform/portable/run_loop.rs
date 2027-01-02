//! Linux and Windows ask nothing of the main thread.

/// Runs `work` while the engine can use the main thread. Call it there.
pub fn serve<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    work()
}
