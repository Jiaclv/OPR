//! Port of the odoo.service and odoo.cli packages: RPC services, the server, the command line
//!
//! STATUS: not started.

pub mod cli_cloc;
pub mod cli_command;
pub mod cli_db;
pub mod cli_deploy;
pub mod cli_duplicate;
pub mod cli_help;
pub mod cli_i18n;
pub mod cli_module;
pub mod cli_neutralize;
pub mod cli_obfuscate;
pub mod cli_scaffold;
pub mod cli_server;
pub mod cli_shell;
pub mod cli_start;
pub mod cli_upgrade_code;
pub mod common;
pub mod model;
pub mod server;
pub mod server_threaded;
pub mod server_workers;

/// Everything a port of code in this layer usually imports.
pub mod prelude {
    pub use odoo::prelude::*;
}
