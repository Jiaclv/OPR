//! The routes of the addon: one module per porting unit under
//! `src/controllers/`, each listing its routes with `defs()`.

use odoo_http::routing_map::Route;


pub mod backend;
pub mod main;
pub mod main_2;
pub mod main_3;
pub mod model_page;

/// Every route of the addon (docs/HTTP_DESIGN.md §3).
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    routes.extend(backend::defs());
    routes.extend(main::defs());
    routes.extend(main_2::defs());
    routes.extend(main_3::defs());
    routes.extend(model_page::defs());
    routes
}
