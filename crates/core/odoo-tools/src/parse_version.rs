//! Port of `odoo/tools/parse_version.py` (unit: tools-b).
//!
//! `parse_version` lives in the base crate (`odoo::parse_version`, port of
//! `odoo/tools/parse_version.py`) because `odoo.sql_db` needs it; it is
//! re-exported here under the same module name, as the Python package does
//! (`from odoo.tools.parse_version import parse_version`).

pub use odoo::parse_version::parse_version;
