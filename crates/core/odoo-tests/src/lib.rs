//! Port of the odoo.tests package: the test harness and its base cases
//!
//! STATUS: not started.

pub mod case;
pub mod common;
pub mod common_http;
pub mod form;
pub mod loader;
pub mod reports;
pub mod result;
pub mod shell;
pub mod suite;
pub mod tag_selector;
pub mod test_cursor;
pub mod test_module_operations;

/// Everything a port of code in this layer usually imports.
pub mod prelude {
    pub use odoo::prelude::*;
}
