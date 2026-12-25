//! Port of `odoo/addons/mail/controllers/websocket.py` (unit mail-ctl-thread):
//! `class WebsocketControllerPresence(WebsocketController)` — override of the
//! websocket controller to add mail features (presence in particular).
//!
//! `peek_notifications` overrides the route of the `bus` addon with `@route()`
//! (the empty decorator inherits the parent options) plus
//! `@add_guest_to_context`; the parent implementation lives in the bus port,
//! so the delegated call stays a `todo!` seam (see the status file).

use std::future::Future;
use std::pin::Pin;

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Route, RouteArgs, RoutingOpts};
use odoo_orm::method::Ret;

use crate::tools::discuss::routes;

use super::shared;

/// The `@store_handler`-free modules have no registration; this module
/// carries no store handler.
pub fn store_handler_specs() -> Vec<(&'static str, &'static str, &'static str, bool)> {
    Vec::new()
}

/// The parent `WebsocketController.peek_notifications` (bus
/// `controllers/websocket.py`, unit bus-ctl-home): the mail override only
/// adds the guest context and delegates.
async fn bus_peek_notifications(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let _ = (req, args);
    todo!(
        "TODO(port): websocket.py:16 uses bus.controllers.websocket.WebsocketController.\
         peek_notifications (unit bus-ctl-home)"
    )
}

/// `peek_notifications(self, channels, last, is_first_poll=False)`
/// (websocket.py:15): `@route()` — the route of the parent controller — plus
/// `@add_guest_to_context`, then `super().peek_notifications(...)`.
fn peek_notifications_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move { bus_peek_notifications(req, args).await })
}

/// The `@route()` route of `peek_notifications`: the options of the parent
/// (`/websocket/peek_notifications`, `type='jsonrpc'`, `auth='public'`,
/// `cors='*'`) with the guest-context wrapper of `add_guest_to_context`.
fn peek_notifications() -> Vec<Route> {
    // `add_guest_to_context` wraps the endpoint (`@route() @add_guest_to_context`)
    let handler = routes::add_guest_to_context(shared::endpoint_of(peek_notifications_endpoint));
    shared::make_route(
        &["/websocket/peek_notifications"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "public")
            .set_option("cors", "*"),
        // `def peek_notifications(self, channels, last, is_first_poll=False)`
        Some(&["channels", "last", "is_first_poll"]),
        "<function odoo.addons.mail.controllers.websocket.WebsocketControllerPresence.\
         peek_notifications>",
        handler,
    )
}

/// `update_bus_presence(self, inactivity_period)` (websocket.py:19):
/// manually update presence of current user, useful when implementing custom
/// websocket code. This is mainly used by Odoo.sh.
fn update_bus_presence_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        // `if "is_websocket_session" not in request.session: raise SessionExpiredException()`
        if !req.session().contains("is_websocket_session") {
            return Err(odoo_http::session::session_expired(odoo_http::session::SESSION_TOO_OLD));
        }
        let inactivity_period = shared::py_int(args.kwargs.req("inactivity_period")?)?;
        let ret = req
            .env()?
            .model("ir.websocket")
            .call("_update_mail_presence", &[Value::Int(inactivity_period)], &Object::new())
            .await?;
        match ret {
            Ret::None | Ret::Value(_) => {}
            Ret::Records(_) => {
                return Err(OdooError::internal(
                    "ir.websocket._update_mail_presence returned a recordset, expected None",
                ))
            }
        }
        // `return {}`
        Ok(req.make_json_response(&Value::object(), Default::default(), None, 200).await?)
    })
}

/// The `@route("/websocket/update_bus_presence", type="jsonrpc",
/// auth="public", cors="*")` route.
fn update_bus_presence() -> Vec<Route> {
    shared::make_route(
        &["/websocket/update_bus_presence"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "public")
            .set_option("cors", "*"),
        // `def update_bus_presence(self, inactivity_period)`
        Some(&["inactivity_period"]),
        "<function odoo.addons.mail.controllers.websocket.WebsocketControllerPresence.\
         update_bus_presence>",
        shared::endpoint_of(update_bus_presence_endpoint),
    )
}

/// The routes of `websocket.py`, in the decorator order.
pub fn defs() -> Vec<Route> {
    let mut defs = Vec::new();
    defs.extend(peek_notifications());
    defs.extend(update_bus_presence());
    defs
}
