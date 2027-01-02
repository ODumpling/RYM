//! Wayland gives no app a key that is not for its window, so the overlay has none.

use anyhow::Result;

use crate::overlay::keys::Key;

pub struct Keys;

impl Keys {
    pub fn new(_: impl Fn(Key) + Send + Sync + 'static) -> Result<Self> {
        Ok(Self)
    }

    /// The keys that work.
    pub fn follow(&mut self, _: Vec<Key>) -> Vec<Key> {
        Vec::new()
    }
}
