//! The Secret Service, which GNOME Keyring, KWallet and KeePassXC have.

use std::collections::HashMap;

use anyhow::{Result, anyhow};
use dbus_secret_service::{EncryptionType, Error, SecretService};

/// Asks for nothing, not even if the keyring is locked.
pub fn exists(service: &str, account: &str) -> bool {
    let found = connect().and_then(|keyring| {
        let found = keyring.search_items(attributes(service, account))?;
        Ok(!found.unlocked.is_empty() || !found.locked.is_empty())
    });
    found.unwrap_or(false)
}

/// The keyring can ask the user first.
pub fn read(service: &str, account: &str) -> Result<Option<Vec<u8>>> {
    let secret = || {
        let keyring = connect()?;
        let found = keyring.search_items(attributes(service, account))?;
        let Some(item) = found.unlocked.iter().chain(&found.locked).next() else {
            return Ok(None);
        };
        item.unlock()?;
        item.get_secret().map(Some)
    };
    secret().map_err(|error| problem("read your API key from", error))
}

pub fn save(service: &str, account: &str, secret: &[u8]) -> Result<()> {
    let saved = || {
        let keyring = connect()?;
        // If there is none yet, the keyring asks the user for its password. The collection `session` would
        // lose the key at the next logout.
        let collection = match keyring.get_default_collection() {
            Err(Error::NoResult) => keyring.create_collection("Default", "default")?,
            found => found?,
        };
        collection.unlock()?;
        let attributes = attributes(service, account);
        collection.create_item(service, attributes, secret, true, "text/plain")?;
        Ok(())
    };
    saved().map_err(|error| problem("save the API key in", error))
}

pub fn delete(service: &str, account: &str) -> Result<()> {
    let deleted = || {
        let keyring = connect()?;
        let found = keyring.search_items(attributes(service, account))?;
        let mut items = found.unlocked.iter().chain(&found.locked);
        items.try_for_each(|item| {
            item.unlock()?;
            item.delete()
        })
    };
    deleted().map_err(|error| problem("remove the API key from", error))
}

fn connect() -> Result<SecretService, Error> {
    SecretService::connect(EncryptionType::Dh)
}

fn attributes<'a>(service: &'a str, account: &'a str) -> HashMap<&'a str, &'a str> {
    HashMap::from([("service", service), ("account", account)])
}

/// An error of the keyring never holds the key.
fn problem(what: &str, error: Error) -> anyhow::Error {
    anyhow!("RYM cannot {what} the keyring ({error}). It needs one, such as GNOME Keyring.")
}
