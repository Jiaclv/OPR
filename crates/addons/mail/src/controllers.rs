//! The routes of the addon: one module per porting unit under
//! `src/controllers/`, each listing its routes with `defs()`.

use odoo_http::routing_map::Route;


pub mod attachment;
pub mod thread;
pub mod discuss_rtc;

/// Every route of the addon (docs/HTTP_DESIGN.md §3).
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    routes.extend(attachment::defs());
    routes.extend(thread::defs());
    routes.extend(discuss_rtc::defs());
    routes
}
