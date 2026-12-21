//! Port of `odoo/_monkeypatches/ast.py`: `ast.literal_eval` wrapped with a
//! size limit, to avoid segmentation faults on huge expressions. The default
//! limit is 100 KiB and can be overridden with the `ODOO_LIMIT_LITEVAL_BUFFER`
//! environment variable.
//!
//! The Rust port parses Python literals with its own small parsers (the
//! `ast.literal_eval` stand-ins): [`check_size`] is the guard they all run
//! before parsing, mirroring what the patched `ast.literal_eval` does.

use odoo::prelude::*;

/// The default limit: 100 KiB (`buffer_size = 102400`).
pub const DEFAULT_BUFFER_SIZE: usize = 102400;

/// The effective buffer size: `ODOO_LIMIT_LITEVAL_BUFFER` when it holds an
/// integer, the 100 KiB default otherwise (a wrong value logs the patch's
/// error message).
pub fn buffer_size() -> usize {
    match std::env::var("ODOO_LIMIT_LITEVAL_BUFFER") {
        Ok(buffer_size_env) if !buffer_size_env.is_empty() => {
            if buffer_size_env.chars().all(|c| c.is_ascii_digit()) {
                // Python's int() is unbounded; anything a usize cannot hold
                // simply exceeds every possible buffer.
                buffer_size_env.parse::<usize>().unwrap_or(usize::MAX)
            } else {
                log::error!("ODOO_LIMIT_LITEVAL_BUFFER has to be an integer, defaulting to 100KiB");
                DEFAULT_BUFFER_SIZE
            }
        }
        _ => DEFAULT_BUFFER_SIZE,
    }
}

/// The check the patched `literal_eval(expr)` makes before parsing: a string
/// expression longer than the buffer raises `ValueError` ("expression can't
/// exceed buffer limit").
pub fn check_size(expr: &str) -> OdooResult<()> {
    if expr.chars().count() > buffer_size() {
        return Err(OdooError::internal("expression can't exceed buffer limit"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The environment variable is process-global: serialize the tests that
    /// read or set it.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn size_over_default_limit_is_rejected() {
        let _guard = ENV_LOCK.lock().unwrap();
        std::env::remove_var("ODOO_LIMIT_LITEVAL_BUFFER");
        // exactly at the limit (102398 chars + 2 quotes = 102400): accepted
        let at_limit = format!("'{}'", "a".repeat(DEFAULT_BUFFER_SIZE - 2));
        assert!(check_size(&at_limit).is_ok());
        // one char more (102401): the patch's ValueError
        let too_big = format!("'{}'", "a".repeat(DEFAULT_BUFFER_SIZE - 1));
        let err = check_size(&too_big).unwrap_err().to_string();
        assert_eq!(err, "expression can't exceed buffer limit");
        std::env::remove_var("ODOO_LIMIT_LITEVAL_BUFFER");
    }

    #[test]
    fn env_var_overrides_the_limit() {
        let _guard = ENV_LOCK.lock().unwrap();
        std::env::set_var("ODOO_LIMIT_LITEVAL_BUFFER", "10");
        assert_eq!(buffer_size(), 10);
        assert!(check_size("abcdefghijkl").is_err());
        assert!(check_size("abc").is_ok());
        // a non-integer value logs an error and falls back to the default
        std::env::set_var("ODOO_LIMIT_LITEVAL_BUFFER", "huge");
        assert_eq!(buffer_size(), DEFAULT_BUFFER_SIZE);
        // an empty value is falsy in Python: default, no error
        std::env::set_var("ODOO_LIMIT_LITEVAL_BUFFER", "");
        assert_eq!(buffer_size(), DEFAULT_BUFFER_SIZE);
        std::env::remove_var("ODOO_LIMIT_LITEVAL_BUFFER");
    }
}
