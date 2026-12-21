//! Port of `odoo/tools/constants.py` (unit: tools-b).
//!
//! Module-wide constants. The date-format constants already live in the base
//! crate (`odoo::value`, defined there for `Value::Date`/`Datetime`); they are
//! re-exported here under the same names as in Python (where they are defined
//! in `odoo/tools/misc.py`).

pub const SCRIPT_EXTENSIONS: [&str; 1] = ["js"];

pub const STYLE_EXTENSIONS: [&str; 4] = ["css", "scss", "sass", "less"];

pub const TEMPLATE_EXTENSIONS: [&str; 1] = ["xml"];

pub const FONT_EXTENSIONS: [&str; 2] = ["woff", "woff2"];

pub const BINARY_EXTENSIONS: [&str; 2] = FONT_EXTENSIONS;

/// SCRIPT_EXTENSIONS + STYLE_EXTENSIONS + TEMPLATE_EXTENSIONS + BINARY_EXTENSIONS
pub const ASSET_EXTENSIONS: [&str; 8] =
    ["js", "css", "scss", "sass", "less", "xml", "woff", "woff2"];

/// The debuggers the `--dev=debugger` option can start.
pub const SUPPORTED_DEBUGGER: [&str; 4] = ["pdb", "ipdb", "wdb", "pudb"];

/// Unique sentinel object (`EXTERNAL_ASSET = object()` in Python). All copies
/// of the `ExternalAsset` value are one and the same sentinel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExternalAsset;

#[allow(non_upper_case_globals)]
pub static EXTERNAL_ASSET: ExternalAsset = ExternalAsset;

/// Maximum number of records in an IN clause.
pub const IN_MAX: i64 = 1000;

/// Maximum number of records in a recordset to consider it as "big" and avoid prefetching.
pub const BIG_RECORDSET_SIZE: i64 = 10_000;

/// Maximuum number of records to clean in a single transaction.
pub const GC_UNLINK_LIMIT: i64 = 100_000;

// The date formats defined in `odoo/tools/misc.py`; the base crate holds them.
pub use odoo::value::{
    DEFAULT_SERVER_DATE_FORMAT, DEFAULT_SERVER_DATETIME_FORMAT, DEFAULT_SERVER_TIME_FORMAT,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_asset_extensions_concat() {
        // Python: SCRIPT_EXTENSIONS + STYLE_EXTENSIONS + TEMPLATE_EXTENSIONS + BINARY_EXTENSIONS
        let mut all: Vec<&str> = Vec::new();
        all.extend(SCRIPT_EXTENSIONS);
        all.extend(STYLE_EXTENSIONS);
        all.extend(TEMPLATE_EXTENSIONS);
        all.extend(BINARY_EXTENSIONS);
        assert_eq!(all, ASSET_EXTENSIONS);
    }

    #[test]
    fn test_sentinel_identity() {
        assert_eq!(EXTERNAL_ASSET, EXTERNAL_ASSET);
    }

    #[test]
    fn test_date_formats() {
        assert_eq!(DEFAULT_SERVER_DATE_FORMAT, "%Y-%m-%d");
        assert_eq!(DEFAULT_SERVER_DATETIME_FORMAT, "%Y-%m-%d %H:%M:%S");
        assert_eq!(DEFAULT_SERVER_TIME_FORMAT, "%H:%M:%S");
    }

    #[test]
    fn test_numeric_constants() {
        assert_eq!(IN_MAX, 1000);
        assert_eq!(BIG_RECORDSET_SIZE, 10_000);
        assert_eq!(GC_UNLINK_LIMIT, 100_000);
    }
}
