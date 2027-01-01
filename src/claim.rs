//! Keeps two processes from doing what only one may do at a time.

use std::fs::{self, File, TryLockError};
use std::path::Path;

use anyhow::{Context, Result};

/// A locked file. macOS releases the lock when this is dropped, and also if the process crashes or
/// is killed.
pub struct Claim {
    _file: File,
}

impl Claim {
    /// Hold it while you listen for the shortcuts. The app and the tool would both type each
    /// transcript. `None` if another process has it.
    pub fn take() -> Result<Option<Self>> {
        Self::take_in(&crate::data_dir()?, "dictation.lock")
    }

    /// Locks this file, and creates it and its folder first if they are missing. `None` if it is
    /// locked.
    pub fn take_in(dir: &Path, name: &str) -> Result<Option<Self>> {
        fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
        let file = File::create(dir.join(name)).with_context(|| format!("cannot open {name}"))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => {
                Err(error).with_context(|| format!("cannot lock {name}"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_has_it_until_it_is_dropped() {
        let dir = std::env::temp_dir().join(format!("rym-claim-{}", std::process::id()));
        let first = Claim::take_in(&dir, "a.lock").unwrap();
        assert!(first.is_some());
        assert!(Claim::take_in(&dir, "a.lock").unwrap().is_none());
        assert!(Claim::take_in(&dir, "b.lock").unwrap().is_some());
        drop(first);
        assert!(Claim::take_in(&dir, "a.lock").unwrap().is_some());
        fs::remove_dir_all(dir).unwrap();
    }
}
