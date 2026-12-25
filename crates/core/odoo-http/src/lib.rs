//! Port of the odoo.http package: request, response, routing, dispatchers, sessions, server (contract: docs/HTTP_DESIGN.md)
//!
//! STATUS: not started.

pub mod dispatcher;
pub mod facade;
pub mod geoip;
pub mod requestlib;
pub mod response;
pub mod retrying;
pub mod root;
pub mod router;
pub mod routing_map;
pub mod server;
pub mod server_log;
pub mod session;
pub mod stream;
pub mod ws;

/// Everything a port of code in this layer usually imports.
pub mod prelude {
    pub use odoo::prelude::*;
}
