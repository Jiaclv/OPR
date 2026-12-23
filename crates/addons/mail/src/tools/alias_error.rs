//! Port of `odoo/addons/mail/tools/alias_error.py` (unit
//! mail-tls-alias_error).
//!
//! The description of a failed alias, returned by the `_check_alias`-style
//! helpers of the mail models (`mail/models/models.py` constructs it
//! positionally: `(code)`, `(code, message)`, `(code, message, True)`).
//!
//! `@dataclass(frozen=True)`: the fields are the public struct fields and the
//! constructor has the dataclass defaults (`message=''`,
//! `is_config_error=False`); `message` and `is_config_error` are declared
//! `compare=False`, so equality and hashing only look at `code`.

// every ported file starts with the prelude, even this pure-struct one that
// touches no `Value`
#[allow(unused_imports)]
use odoo::prelude::*;

/// Alias error description.
///
/// Arguments:
///     code (str): error code
///     message (str): translated user message
///     is_config_error (bool): whether the error was caused by a mis-configured alias or not
#[derive(Debug, Clone)]
pub struct AliasError {
    /// `code: str`
    pub code: String,
    /// `message: str = ''` (not compared)
    pub message: String,
    /// `is_config_error: bool = False` (not compared)
    pub is_config_error: bool,
}

impl AliasError {
    /// `AliasError(code, message='', is_config_error=False)` — the dataclass
    /// defaults; the other forms are the struct literal
    /// (`AliasError { code: .., message: .., is_config_error: true }`).
    pub fn new(code: impl Into<String>) -> Self {
        AliasError { code: code.into(), message: String::new(), is_config_error: false }
    }
}

/// The dataclass `__eq__`: `message` and `is_config_error` carry
/// `compare=False`, only the code compares (and hashes — the frozen dataclass
/// is hashable on the same fields).
impl PartialEq for AliasError {
    fn eq(&self, other: &Self) -> bool {
        self.code == other.code
    }
}

impl Eq for AliasError {}

impl std::hash::Hash for AliasError {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.code.hash(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// The three positional forms of the Python constructor.
    #[test]
    fn constructor_forms() {
        let error = AliasError::new("error_follower_not_following");
        assert_eq!(error.code, "error_follower_not_following");
        assert_eq!(error.message, "");
        assert!(!error.is_config_error);

        let error = AliasError {
            message: "incorrectly configured alias".to_string(),
            ..AliasError::new("config_follower_no_partners")
        };
        assert_eq!(error.message, "incorrectly configured alias");
        assert!(!error.is_config_error);

        let error = AliasError {
            code: "config_follower_no_record".to_string(),
            message: String::new(),
            is_config_error: true,
        };
        assert!(error.is_config_error);
    }

    /// `compare=False`: two errors with the same code are equal whatever their
    /// message, and hash the same.
    #[test]
    fn equality_on_code_only() {
        let error = AliasError::new("error_partners_no_partner");
        let other = AliasError {
            is_config_error: true,
            message: "restricted to known authors".to_string(),
            ..AliasError::new("error_partners_no_partner")
        };
        assert_eq!(error, other);

        let other_code = AliasError::new("other_code");
        assert_ne!(error, other_code);

        let mut set = HashSet::new();
        set.insert(error.clone());
        assert!(set.contains(&other));
        set.insert(other);
        assert_eq!(set.len(), 1, "same code, one entry");
        set.insert(other_code);
        assert_eq!(set.len(), 2);
    }
}
