//! Port of `odoo/addons/mail/controllers/guest.py` (unit mail-ctl-attachment):
//! `class GuestController(http.Controller)` and its `update_name` route.

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Route, RouteArgs, RoutingOpts};

use super::shared::{endpoint_of, make_route, py_int, recs_eq, ret_to_recs, ret_value};
use crate::tools::discuss::routes::mail_route;

/// `GuestController.mail_guest_update_name(self, guest_id, name)`
/// (guest.py:12) (`@mail_route("/mail/guest/update_name", methods=["POST"],
/// type="jsonrpc", auth="public")`).
async fn mail_guest_update_name(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let guest_id = py_int(args.kwargs.req("guest_id")?)?;
    let name = args.kwargs.req("name")?.clone();
    // `guest = request.env["mail.guest"]._get_guest_from_context()`
    let guest = ret_to_recs(
        env.model("mail.guest").call("_get_guest_from_context", &[], &Object::new()).await?,
        &env,
        "mail.guest",
    )?;
    let guest_to_rename_sudo = env.model("mail.guest").browse(guest_id).sudo(true).exists().await?;
    if guest_to_rename_sudo.is_empty() {
        // raise NotFound()
        return Err(req.not_found(None));
    }
    let is_admin = ret_value(
        env.user().call("_is_admin", &[], &Object::new()).await?,
        "res.users._is_admin",
    )?
    .is_truthy();
    // `if guest_to_rename_sudo != guest and not request.env.user._is_admin():`
    // — the Python `!=` of recordsets is the negation of the ids-set equality
    // (shared::recs_eq).
    if !recs_eq(&guest_to_rename_sudo, &guest) && !is_admin {
        return Err(req.not_found(None));
    }
    guest_to_rename_sudo.call("_update_name", &[name], &Object::new()).await?;
    // Python: the method returns None
    Ok(req.make_json_response(&null, Default::default(), None, 200).await?)
}

/// The routes of `guest.py`.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    // @mail_route("/mail/guest/update_name", methods=["POST"], type="jsonrpc", auth="public")
    let mut renamed = make_route(
        &["/mail/guest/update_name"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("methods", ["POST"])
            .set_option("auth", "public"),
        Some(&["guest_id", "name"]),
        "<function odoo.addons.mail.controllers.guest.GuestController.mail_guest_update_name>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { mail_guest_update_name(req, args).await })),
    );
    routes.push(mail_route(renamed.remove(0)));
    routes
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_http::routing_map::{Auth, RouteType};

    /// The route against the Python decorator.
    #[test]
    fn defs_route_metadata() {
        let routes = defs();
        assert_eq!(routes.len(), 1);
        let route = &routes[0];
        assert_eq!(route.path, "/mail/guest/update_name");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.type_, RouteType::JsonRpc));
        assert!(matches!(route.auth, Auth::Public));
        assert_eq!(route.cors, None);
    }
}
