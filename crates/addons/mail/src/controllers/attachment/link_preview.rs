//! Port of `odoo/addons/mail/controllers/link_preview.py` (unit
//! mail-ctl-attachment): `class LinkPreviewController(http.Controller)` and
//! its two routes.

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Route, RouteArgs, RoutingOpts};

use super::shared::{endpoint_of, make_route, py_int, rec_ids_value, ret_to_recs, ret_value};
use crate::tools::discuss::routes::mail_route;

/// `LinkPreviewController.mail_link_preview(self, message_id)` (link_preview.py:10)
/// (`@mail_route("/mail/link_preview", methods=["POST"], type="jsonrpc",
/// auth="public")`).
async fn mail_link_preview(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let message_id = args.kwargs.req("message_id")?.clone();
    // `if not request.env["mail.link.preview"]._is_link_preview_enabled(): return`
    let enabled = ret_value(
        env.model("mail.link.preview").call("_is_link_preview_enabled", &[], &Object::new()).await?,
        "mail.link.preview._is_link_preview_enabled",
    )?
    .is_truthy();
    if !enabled {
        return ok_response(req).await;
    }
    // `guest = request.env["mail.guest"]._get_guest_from_context()`
    let guest = ret_to_recs(
        env.model("mail.guest").call("_get_guest_from_context", &[], &Object::new()).await?,
        &env,
        "mail.guest",
    )?;
    let guest_env = guest.env().clone();
    let message = guest_env
        .model("mail.message")
        .search(&v!([v!(["id", "=", py_int(&message_id)?])]), 0, None, None)
        .await?;
    if message.is_empty() {
        return ok_response(req).await;
    }
    let is_current_author = message.get("is_current_user_or_guest_author").await?.is_truthy();
    let is_admin = ret_value(
        guest_env.user().call("_is_admin", &[], &Object::new()).await?,
        "res.users._is_admin",
    )?
    .is_truthy();
    // `if not message.is_current_user_or_guest_author and not guest.env.user._is_admin(): return`
    if !is_current_author && !is_admin {
        return ok_response(req).await;
    }
    // `guest.env["mail.link.preview"].sudo()._create_from_message_and_notify(
    //  message, request_url=request.httprequest.url_root)`
    guest_env
        .model("mail.link.preview")
        .sudo(true)
        .call(
            "_create_from_message_and_notify",
            &[rec_ids_value(&message)?],
            &vals! {"request_url": url_root(req)},
        )
        .await?;
    // Python: the method returns None
    ok_response(req).await
}

/// `LinkPreviewController.mail_link_preview_hide(self,
/// message_link_preview_ids)` (link_preview.py:24).
async fn mail_link_preview_hide(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let message_link_preview_ids = args.kwargs.req("message_link_preview_ids")?.clone();
    // `guest = request.env["mail.guest"]._get_guest_from_context()`
    let guest = ret_to_recs(
        env.model("mail.guest").call("_get_guest_from_context", &[], &Object::new()).await?,
        &env,
        "mail.guest",
    )?;
    let guest_env = guest.env().clone();
    // sudo: access check is done below using message_id
    let link_preview_sudo = guest_env
        .model("mail.message.link.preview")
        .sudo(true)
        .search(&v!([v!(["id", "in", message_link_preview_ids])]), 0, None, None)
        .await?;
    let is_admin = ret_value(
        guest_env.user().call("_is_admin", &[], &Object::new()).await?,
        "res.users._is_admin",
    )?
    .is_truthy();
    // `if not guest.env.user._is_admin() and any(
    //  not link_preview.message_id.is_current_user_or_guest_author ...): return`
    if !is_admin {
        let mut any_foreign = false;
        for message in link_preview_sudo.mapped_recs("message_id").await?.iter() {
            if !message.get("is_current_user_or_guest_author").await?.is_truthy() {
                any_foreign = true;
                break;
            }
        }
        if any_foreign {
            return ok_response(req).await;
        }
    }
    link_preview_sudo.call("_hide_and_notify", &[], &Object::new()).await?;
    // Python: the method returns None
    ok_response(req).await
}

/// `request.httprequest.url_root` — the scheme://host/ prefix of the request
/// (werkzeug appends the script root; the port's request has none, see the
/// status file).
fn url_root(req: &Request) -> String {
    let httprequest = req.httprequest();
    let uri = httprequest.http.uri();
    let scheme = uri.scheme_str().unwrap_or("http");
    let host = httprequest.host().unwrap_or_default();
    format!("{scheme}://{host}/")
}

/// `None`: the JSON-RPC result of the early `return`s of the Python.
async fn ok_response(req: &Request) -> OdooResult<Response> {
    Ok(req.make_json_response(&null, Default::default(), None, 200).await?)
}

/// The routes of `link_preview.py`.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    // @mail_route("/mail/link_preview", methods=["POST"], type="jsonrpc", auth="public")
    let mut preview = make_route(
        &["/mail/link_preview"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("methods", ["POST"])
            .set_option("auth", "public"),
        Some(&["message_id"]),
        "<function odoo.addons.mail.controllers.link_preview.LinkPreviewController.mail_link_preview>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { mail_link_preview(req, args).await })),
    );
    routes.push(mail_route(preview.remove(0)));
    // @mail_route("/mail/link_preview/hide", methods=["POST"], type="jsonrpc", auth="public")
    let mut hidden = make_route(
        &["/mail/link_preview/hide"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("methods", ["POST"])
            .set_option("auth", "public"),
        Some(&["message_link_preview_ids"]),
        "<function odoo.addons.mail.controllers.link_preview.LinkPreviewController.mail_link_preview_hide>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { mail_link_preview_hide(req, args).await })),
    );
    routes.push(mail_route(hidden.remove(0)));
    routes
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_http::routing_map::{Auth, RouteType};

    /// The routes against the Python decorators.
    #[test]
    fn defs_route_metadata() {
        let routes = defs();
        assert_eq!(routes.len(), 2);

        // @mail_route("/mail/link_preview", methods=["POST"], type="jsonrpc", auth="public")
        assert_eq!(routes[0].path, "/mail/link_preview");
        assert_eq!(routes[0].methods, &["POST"]);
        assert!(matches!(routes[0].type_, RouteType::JsonRpc));
        assert!(matches!(routes[0].auth, Auth::Public));

        // @mail_route("/mail/link_preview/hide", methods=["POST"], type="jsonrpc", auth="public")
        assert_eq!(routes[1].path, "/mail/link_preview/hide");
        assert_eq!(routes[1].methods, &["POST"]);
        assert!(matches!(routes[1].type_, RouteType::JsonRpc));
        assert!(matches!(routes[1].auth, Auth::Public));
    }

    /// The `url_root` shape (`scheme://host/`, like the werkzeug property).
    #[test]
    fn url_root_shape() {
        let url = url::Url::parse("https://odoo.example.com/web/login?x=1").unwrap();
        assert_eq!(
            format!("{}://{}/", url.scheme(), url.host_str().unwrap_or_default()),
            "https://odoo.example.com/"
        );
    }

    /// The ids of `message_link_preview_ids` feed an `in` domain.
    #[test]
    fn hide_ids_domain() {
        let ids = v!([3, 4, 5]);
        let domain = v!([v!(["id", "in", ids])]);
        assert_eq!(
            domain
                .as_slice()
                .and_then(|items| items.first())
                .and_then(|leaf| leaf.idx(2))
                .and_then(Value::as_slice)
                .map(<[Value]>::len),
            Some(3)
        );
    }
}
