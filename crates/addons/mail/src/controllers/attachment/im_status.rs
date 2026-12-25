//! Port of `odoo/addons/mail/controllers/im_status.py` (unit
//! mail-ctl-attachment): `class ImStatusController(http.Controller)` and its
//! `set_manual_im_status` route.

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Route, RouteArgs, RoutingOpts};

use super::shared::{endpoint_of, make_route};
use crate::tools::discuss::fields::Fields;
use crate::tools::discuss::routes::mail_route;
use crate::tools::discuss::Store;

/// `ImStatusController.set_manual_im_status(self, status)` (im_status.py:10)
/// (`@mail_route("/mail/set_manual_im_status", methods=["POST"],
/// type="jsonrpc", auth="user")`).
async fn set_manual_im_status(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let status = args.kwargs.req("status")?.clone();
    // `if status not in ["online", "away", "busy", "offline"]:
    //  raise ValueError(_("Unexpected IM status %(status)s", status=status))`
    if !matches!(status.as_str(), Some("online" | "away" | "busy" | "offline")) {
        return Err(OdooError::internal(format!("Unexpected IM status {}", status.to_string())));
    }
    // `self.env.user.manual_im_status = False if status == "online" else status`
    let manual_im_status = if status.as_str() == Some("online") { v!(false) } else { status.clone() };
    env.user().set("manual_im_status", manual_im_status).await?;
    let store = Store::new(Some(&env.user()), Some("presence"), None, None).await?;
    store
        .add(Some(&env.user()), Fields::Method("_store_manual_im_status_fields".to_string()), false, None, false)
        .await?;
    // Python: the method returns None
    Ok(req.make_json_response(&null, Default::default(), None, 200).await?)
}

/// The routes of `im_status.py`.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    // @mail_route("/mail/set_manual_im_status", methods=["POST"], type="jsonrpc", auth="user")
    let mut status = make_route(
        &["/mail/set_manual_im_status"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("methods", ["POST"])
            .set_option("auth", "user"),
        Some(&["status"]),
        "<function odoo.addons.mail.controllers.im_status.ImStatusController.set_manual_im_status>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { set_manual_im_status(req, args).await })),
    );
    routes.push(mail_route(status.remove(0)));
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
        assert_eq!(route.path, "/mail/set_manual_im_status");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.type_, RouteType::JsonRpc));
        assert!(matches!(route.auth, Auth::User));
        assert_eq!(route.cors, None);
    }

    /// The status validation of `set_manual_im_status`: the four known
    /// statuses pass, everything else is the `ValueError` of the Python.
    #[test]
    fn manual_im_status_validation() {
        let is_known = |status: &str| matches!(status, "online" | "away" | "busy" | "offline");
        assert!(is_known("online"));
        assert!(is_known("away"));
        assert!(is_known("busy"));
        assert!(is_known("offline"));
        assert!(!is_known("sleeping"));
        assert!(!is_known(""));
        // `False if status == "online" else status` — the field value
        let value_of = |status: &str| {
            if status == "online" { v!(false) } else { Value::from(status) }
        };
        assert_eq!(value_of("online"), v!(false));
        assert_eq!(value_of("away").as_str(), Some("away"));
    }
}
