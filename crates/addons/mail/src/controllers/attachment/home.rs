//! Port of `odoo/addons/mail/controllers/home.py` (unit mail-ctl-attachment):
//! `class Home(WebHome)` — the mail override of the web client controller.
//!
//! `@http.route()` with no argument keeps the routing of the parent method
//! (web/controllers/home.py:49: `/web`, `/odoo`, `/odoo/<path:subpath>`,
//! `/scoped_app/<path:subpath>`, type http, auth none,
//! readonly=_web_client_readonly): the port declares the same paths with an
//! (almost) empty routing mapping, so the routing map merge of the override
//! chain keeps the parent's values (routing_map.rs, MergedRouting).

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Handler, Route, RouteArgs, RoutingOpts};

use super::shared::endpoint_of;
use crate::tools::discuss::routes::add_guest_to_context;

/// `Home.web_client(self, s_action=None, **kw)` (home.py:12): the web client,
/// with the guest of the request on the context.
///
/// The parent route is the web addon's `Home.web_client` (unit
/// web-ctl-session); the port's override only adds the guest context.
async fn web_client(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    // `return super().web_client(s_action, **kw)` — the routes of the parent
    // controller are the unit web-ctl-session's.
    let _ = (req, args);
    todo!("TODO(port): home.py:13 uses web.controllers.home.Home.web_client (unit web-ctl-session)")
}

/// The routes of `home.py`: the override re-declares the parent paths; the
/// `routing` mapping only carries `type` (like the no-argument
/// `@http.route()`), so the merge keeps the parent's `auth` / `readonly`.
pub fn defs() -> Vec<Route> {
    let handler: Handler = add_guest_to_context(endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { web_client(req, args).await })));
    odoo_http::routing_map::route(
        &["/web", "/odoo", "/odoo/<path:subpath>", "/scoped_app/<path:subpath>"],
        RoutingOpts::new().set_option("type", "http"),
        handler,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The override keeps the parent paths and defines nothing but `type`:
    /// the merge with the web `Home.web_client` route (unit web-ctl-session)
    /// then preserves the parent's auth ('none') and its callable readonly.
    #[test]
    fn override_keeps_the_parent_routing() {
        let routes = defs();
        assert_eq!(
            routes.iter().map(|route| route.path).collect::<Vec<_>>(),
            vec!["/web", "/odoo", "/odoo/<path:subpath>", "/scoped_app/<path:subpath>"],
        );
        for route in &routes {
            // `@http.route()` sets no routing of its own besides the type
            // (which is the parent's anyway); `route` carries the paths in
            // the `routes` key of the mapping
            for key in ["auth", "methods", "csrf", "readonly", "save_session", "cors"] {
                assert!(!route.routing.contains_key(key), "{key} would override the parent");
            }
            assert_eq!(route.routing.get("type").and_then(Value::as_str), Some("http"));
            // no csrf / save_session / cors override of the parent
            assert_eq!(route.csrf, None);
            assert_eq!(route.save_session, None);
            assert_eq!(route.cors, None);
        }
    }
}
