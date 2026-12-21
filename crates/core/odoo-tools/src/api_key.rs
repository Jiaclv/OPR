//! Port of `odoo/tools/api_key.py` (unit: tools-g).
//!
//! Generation and recognition of the Odoo API keys (`res.users.api_key`):
//! a 20-byte random hex token, with an `_oak` suffix and an optional `ro_`
//! prefix for read-only keys.

use rand::Rng;

pub const TOKEN_LENGTH: usize = 20; // in bytes
pub const SUFFIX: &str = "_oak"; // Odoo Api Key, cute
pub const READONLY_PREFIX: &str = "ro_";

/// `new_api_key(*, readonly)`: generate a new random API key.
pub fn new_api_key(readonly: bool) -> String {
    let bytes: [u8; TOKEN_LENGTH] = rand::rng().random();
    let mut key = format!("{}{SUFFIX}", hex::encode(bytes));
    if readonly {
        key = format!("{READONLY_PREFIX}{key}");
    }
    key
}

/// `is_api_key(key)`: determine if the given string is an Odoo API key.
pub fn is_api_key(key: &str) -> bool {
    // Keys generated before commit baa1add2dd (20.1) have neither the
    // prefix nor the suffix: strip them for comparison.
    let token_hex = key.strip_prefix(READONLY_PREFIX).unwrap_or(key);
    let token_hex = token_hex.strip_suffix(SUFFIX).unwrap_or(token_hex);
    token_hex.len() == TOKEN_LENGTH * 2
        && token_hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `is_readonly_api_key(key)`: determine if the given string is a read-only Odoo API key.
pub fn is_readonly_api_key(key: &str) -> bool {
    is_api_key(key) && key.starts_with(READONLY_PREFIX)
}

/// `is_readwrite_api_key(key)`: determine if the given string is a read/write Odoo API key.
pub fn is_readwrite_api_key(key: &str) -> bool {
    is_api_key(key) && !key.starts_with(READONLY_PREFIX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_key_has_the_expected_shape() {
        let key = new_api_key(false);
        assert!(key.len() == TOKEN_LENGTH * 2 + SUFFIX.len(), "{key}");
        assert!(key.ends_with(SUFFIX), "{key}");
        assert!(is_api_key(&key), "{key}");
        assert!(!is_readonly_api_key(&key), "{key}");
        assert!(is_readwrite_api_key(&key), "{key}");

        let ro_key = new_api_key(true);
        assert!(ro_key.starts_with(READONLY_PREFIX), "{ro_key}");
        assert!(is_api_key(&ro_key), "{ro_key}");
        assert!(is_readonly_api_key(&ro_key), "{ro_key}");
        assert!(!is_readwrite_api_key(&ro_key), "{ro_key}");

        // two generated keys differ
        assert_ne!(new_api_key(false), new_api_key(false));
    }

    #[test]
    fn key_recognition() {
        assert!(is_api_key(&format!("{}{SUFFIX}", "a".repeat(40))));
        assert!(is_api_key(&format!("{READONLY_PREFIX}{}{SUFFIX}", "0123456789abcdef".repeat(2) + "01234567")));
        // legacy keys without prefix and suffix
        assert!(is_api_key(&"a".repeat(40)));
        assert!(is_readwrite_api_key(&"a".repeat(40)));
        // uppercase is not a valid token
        assert!(!is_api_key(&"A".repeat(40)));
        // wrong length
        assert!(!is_api_key(&"a".repeat(39)));
        // random text
        assert!(!is_api_key("not an api key at all"));
        assert!(!is_api_key(""));
        // a valid token with the readonly prefix but no suffix is still a key
        let prefixed = format!("{READONLY_PREFIX}{}", "a".repeat(40));
        assert!(is_api_key(&prefixed));
        assert!(is_readonly_api_key(&prefixed));
        assert!(!is_readwrite_api_key(&prefixed));
    }
}
