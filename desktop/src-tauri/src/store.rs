//! Settings that survive a restart.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use anyhow::{Context, Result, anyhow};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// A folder with one JSON file per feature, so that features do not share a format or a writer.
#[derive(Clone)]
pub struct Store(PathBuf);

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self(dir)
    }

    /// Returns the default if nothing was saved, or if the file is unreadable. The next `save`
    /// replaces such a file, so this keeps a copy of it.
    pub fn load<T: DeserializeOwned + Default>(&self, name: &str) -> T {
        let path = self.path(name);
        let read = match fs::read(&path) {
            Err(error) if error.kind() == ErrorKind::NotFound => return T::default(),
            read => read.context("cannot read it"),
        };
        // The error of `serde_json` can quote the file, which can have the user's prompts.
        let place = |error: serde_json::Error| {
            anyhow!("line {}, column {}", error.line(), error.column()).context("cannot use it")
        };
        read.and_then(|json| serde_json::from_slice(&json).map_err(place))
            .unwrap_or_else(|error| {
                let _ = fs::copy(&path, path.with_extension("json.unreadable"));
                eprintln!("ignoring {}: {error:#}", path.display());
                T::default()
            })
    }

    pub fn save<T: Serialize>(&self, name: &str, value: &T) -> Result<()> {
        let path = self.path(name);
        let new = path.with_extension("json.new");
        fs::create_dir_all(&self.0)
            .and_then(|()| fs::write(&new, serde_json::to_vec_pretty(value)?))
            .and_then(|()| fs::rename(&new, &path))
            .with_context(|| format!("cannot save {}", path.display()))
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name).with_extension("json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_saved_values_and_falls_back_to_the_default() {
        let dir = std::env::temp_dir().join(format!("rym-store-{}", std::process::id()));
        let store = Store::new(dir.join("settings"));
        assert!(store.load::<Vec<u8>>("a").is_empty());
        store.save("a", &[1, 2]).unwrap();
        store.save("a", &[3]).unwrap();
        store.save("b", &"other").unwrap();
        assert_eq!(store.load::<Vec<u8>>("a"), [3]);
        fs::write(dir.join("settings/a.json"), "{").unwrap();
        assert!(store.load::<Vec<u8>>("a").is_empty());
        store.save("a", &[4]).unwrap();
        let kept = fs::read_to_string(dir.join("settings/a.json.unreadable"));
        assert_eq!(kept.unwrap(), "{");
        assert_eq!(store.load::<String>("b"), "other");
        fs::remove_dir_all(dir).unwrap();
    }
}
