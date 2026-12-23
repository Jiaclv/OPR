//! Port of the `odoo.tools` package: the utilities that do not need the ORM.
//!
//! One Rust module per Python file (`odoo/tools/foo.py` is `odoo_tools::foo`).
//! `tools/config.py` and `tools/parse_version.py` live in the base crate
//! (`odoo::config`, `odoo::parse_version`) because `sql_db` needs them;
//! `tools/convert.py` and `tools/translate.py` need the registry and live in
//! the `odoo-modules` crate.

pub mod _monkeypatches;
pub mod api_key;
pub mod appdirs;
pub mod bank_account_number;
pub mod barcode;
pub mod binary;
pub mod business_data;
pub mod cloc;
pub mod constants;
pub mod date_utils;
pub mod duplicate;
pub mod facade;
pub mod float_utils;
pub mod func;
pub mod i18n;
pub mod image;
pub mod intervals;
pub mod js_transpiler;
pub mod json;
pub mod lru;
pub mod mail;
pub mod mimetypes;
pub mod misc;
pub mod osutil;
pub mod parse_version;
pub mod partner_identifier_validation;
pub mod partner_identifiers;
pub mod pdf;
pub mod pofile;
pub mod profiler;
pub mod rendering_tools;
pub mod safe_eval;
pub mod send_file;
pub mod set_expression;
pub mod sourcemap_generator;
pub mod speedscope;
pub mod sql;
pub mod template_inheritance;
pub mod urls;
pub mod useragents;
pub mod view_validation;
pub mod which;
pub mod xml_utils;

pub use odoo::parse_version::parse_version;

/// Everything a port of code that uses `odoo.tools` usually imports.
pub mod prelude {
    pub use odoo::prelude::*;
}