//! The keychain. The service of an item is the name that the user sees in Keychain Access.

use anyhow::{Result, bail};
use security_framework::item::{ItemClass, ItemSearchOptions, Limit};
use security_framework::passwords;

/// `errSecItemNotFound`
const NOT_FOUND: i32 = -25300;

pub fn exists(service: &str, account: &str) -> bool {
    let found = ItemSearchOptions::new()
        .class(ItemClass::generic_password())
        .service(service)
        .account(account)
        .load_attributes(true)
        .limit(Limit::Max(1))
        .search();
    found.is_ok_and(|found| !found.is_empty())
}

/// macOS can ask the user first.
pub fn read(service: &str, account: &str) -> Result<Option<Vec<u8>>> {
    match passwords::get_generic_password(service, account) {
        Ok(secret) => Ok(Some(secret)),
        Err(error) if error.code() == NOT_FOUND => Ok(None),
        Err(error) => bail!(
            "RYM cannot read your API key from the keychain (error {}).",
            error.code()
        ),
    }
}

pub fn save(service: &str, account: &str, secret: &[u8]) -> Result<()> {
    passwords::set_generic_password(service, account, secret).or_else(|error| {
        bail!(
            "RYM cannot save the API key in the keychain (error {}).",
            error.code()
        )
    })
}

pub fn delete(service: &str, account: &str) -> Result<()> {
    match passwords::delete_generic_password(service, account) {
        Err(error) if error.code() != NOT_FOUND => bail!(
            "RYM cannot remove the API key from the keychain (error {}).",
            error.code()
        ),
        _ => Ok(()),
    }
}
