//! The user's API key, in the keychain of the system and nowhere else.

use anyhow::Result;

use crate::platform::keychain;

const ACCOUNT: &str = "API key";

/// Has no `Debug`, so that it cannot get into a log.
pub struct Key(String);

impl Key {
    /// Takes only what fits into a header.
    pub fn parse(typed: &str) -> Option<Self> {
        let key = typed.trim();
        let fits = !key.is_empty() && key.bytes().all(|byte| byte.is_ascii_graphic());
        fits.then(|| Self(key.into()))
    }

    /// Only for the header of a request.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

/// Where the system keeps the key. This is the name that the user sees there.
pub struct Item<'a>(pub &'a str);

impl Item<'_> {
    /// Does not read the key, so the system has nothing to ask the user.
    pub fn exists(&self) -> bool {
        keychain::exists(self.0, ACCOUNT)
    }

    /// `None` if there is no key. The system can ask the user first, so do not call it on the main
    /// thread.
    pub fn read(&self) -> Result<Option<Key>> {
        let key = keychain::read(self.0, ACCOUNT)?;
        Ok(key.and_then(|key| Key::parse(&String::from_utf8(key).ok()?)))
    }

    /// Replaces the present key.
    pub fn save(&self, key: &Key) -> Result<()> {
        keychain::save(self.0, ACCOUNT, key.0.as_bytes())
    }

    pub fn delete(&self) -> Result<()> {
        keychain::delete(self.0, ACCOUNT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_fits_into_a_header_is_a_key() {
        assert_eq!(Key::parse(" sk-a\n").unwrap().0, "sk-a");
        for no in ["", " ", "a b", "a\r\nb", "schlüssel"] {
            assert!(Key::parse(no).is_none());
        }
    }
}
