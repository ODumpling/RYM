//! The user's API key in the login keychain, and nowhere else.

use anyhow::{Result, bail};
use security_framework::item::{ItemClass, ItemSearchOptions, Limit};
use security_framework::passwords;

const ACCOUNT: &str = "API key";

/// `errSecItemNotFound`
const NOT_FOUND: i32 = -25300;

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

/// The item in the keychain. Its service is the name that the user sees in Keychain Access.
pub struct Item<'a>(pub &'a str);

impl Item<'_> {
    /// Does not read the key, so macOS has nothing to ask the user.
    pub fn exists(&self) -> bool {
        let found = ItemSearchOptions::new()
            .class(ItemClass::generic_password())
            .service(self.0)
            .account(ACCOUNT)
            .load_attributes(true)
            .limit(Limit::Max(1))
            .search();
        found.is_ok_and(|found| !found.is_empty())
    }

    /// `None` if there is no key. macOS can ask the user first, so do not call it on the main thread.
    pub fn read(&self) -> Result<Option<Key>> {
        match passwords::get_generic_password(self.0, ACCOUNT) {
            Ok(key) => Ok(String::from_utf8(key).ok().and_then(|key| Key::parse(&key))),
            Err(error) if error.code() == NOT_FOUND => Ok(None),
            Err(error) => bail!(
                "RYM cannot read your API key from the keychain (error {}).",
                error.code()
            ),
        }
    }

    /// Replaces the present key.
    pub fn save(&self, key: &Key) -> Result<()> {
        passwords::set_generic_password(self.0, ACCOUNT, key.0.as_bytes()).or_else(|error| {
            bail!(
                "RYM cannot save the API key in the keychain (error {}).",
                error.code()
            )
        })
    }

    pub fn delete(&self) -> Result<()> {
        match passwords::delete_generic_password(self.0, ACCOUNT) {
            Err(error) if error.code() != NOT_FOUND => bail!(
                "RYM cannot remove the API key from the keychain (error {}).",
                error.code()
            ),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Deleted(String);

    impl Drop for Deleted {
        fn drop(&mut self) {
            let _ = Item(&self.0).delete();
        }
    }

    /// Uses an item of its own in the login keychain, and removes it.
    #[test]
    fn a_key_can_be_saved_replaced_and_deleted() {
        let service = format!("io.github.odumpling.rym.unit-test-{}", std::process::id());
        let service = Deleted(service);
        let item = Item(&service.0);
        let read = || item.read().unwrap().map(|key| key.0);
        assert!(!item.exists() && read().is_none());
        item.delete().unwrap();
        for key in ["first", "second"] {
            item.save(&Key::parse(key).unwrap()).unwrap();
            assert!(item.exists());
            assert_eq!(read().as_deref(), Some(key));
        }
        item.delete().unwrap();
        assert!(!item.exists() && read().is_none());
    }

    #[test]
    fn only_what_fits_into_a_header_is_a_key() {
        assert_eq!(Key::parse(" sk-a\n").unwrap().0, "sk-a");
        for no in ["", " ", "a b", "a\r\nb", "schlüssel"] {
            assert!(Key::parse(no).is_none());
        }
    }
}
