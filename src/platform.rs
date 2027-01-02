//! What every system does in its own way. Each has a folder with the same modules, and the rest of
//! RYM calls them without knowing which one it got. If one lacks something, RYM does not compile for
//! that system.

#[cfg_attr(target_os = "linux", path = "platform/linux/mod.rs")]
#[cfg_attr(target_os = "macos", path = "platform/macos/mod.rs")]
#[cfg_attr(windows, path = "platform/windows/mod.rs")]
mod system;

pub use self::system::*;
