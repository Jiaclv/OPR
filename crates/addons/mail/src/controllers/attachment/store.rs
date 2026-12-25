//! Port of `odoo/addons/mail/controllers/store.py` (unit mail-ctl-attachment):
//! `class StoreController(http.Controller)` — the `/mail/store` route and
//! the store dispatch every discuss fetch goes through.
//!
//! Extend this class and decorate your own methods with `@store_handler` to
//! add store handlers. In the port the handlers are the `store_*` functions
//! of the sibling modules and the registrations live in their
//! `register_store_handlers()` functions.
//!
//! `_process_request_loop` runs `store_handler_registry.execute_for_user`,
//! which is the `todo!()` seam of the tools unit (it dispatches to the
//! `StoreController` methods — this port).

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Controller, Route, RouteArgs, ReadonlyDyn, RoutingOpts};

use super::shared::{endpoint_of, make_route, store_as_dict};
use crate::tools::discuss::routes::mail_route;
use crate::tools::discuss::{Store, StoreHandle};

/// `StoreController.mail_store(self, fetch_params, context=None)`
/// (store.py:15): returns store data for the given fetch_params
/// (`@mail_route("/mail/store", methods=["POST"], type="jsonrpc",
/// auth="public", readonly=lambda self, *_: self._is_mail_fetch_readonly())`).
async fn mail_store(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let env = req.env()?;
    let fetch_params = args.kwargs.req("fetch_params")?.clone();
    let context = args.kwargs.get("context").and_then(Value::as_object).cloned();
    // `context_user_id = context.get("uid") if context else None`
    let context_user_id = context.as_ref().and_then(|context| context.get("uid")).cloned();
    let store = Store::new(None, None, None, None).await?;
    // `if context_user_id and (not self.env.user or context_user_id != self.env.user.id):
    //  return store` — the user has been logged out in the meantime
    let env_user_id = env.user().id().ok().map(|id| id.to_value());
    let same_user = match (&context_user_id, &env_user_id) {
        (Some(context_user_id), Some(env_user_id)) => {
            context_user_id.is_truthy() && context_user_id.py_eq(env_user_id)
        }
        (Some(context_user_id), None) => !context_user_id.is_truthy(),
        _ => true,
    };
    if !same_user {
        return respond_store(req, &store).await;
    }
    if let Some(context) = context {
        // `request.update_context(**context)`
        req.update_context(context)?;
    }
    _process_request_loop(&env, &store, &fetch_params).await?;
    respond_store(req, &store).await
}

/// The JSON-RPC answer of a `mail_store` call: the store serializes through
/// its `as_dict` (the Python handler returns the store object, which the
/// JSON-RPC dispatcher feeds to `json_default`).
async fn respond_store(req: &Request, store: &StoreHandle) -> OdooResult<Response> {
    let res = store_as_dict(store).await?;
    Ok(req.make_json_response(&res, Default::default(), None, 200).await?)
}

/// The `readonly` callable of the route decorator
/// (`lambda self, *_: self._is_mail_fetch_readonly()`): the route table
/// calls it without a request, so the port reads the task-local request the
/// dispatcher set (`odoo.http.request` in Python).
fn mail_fetch_readonly(_route: &Route, _args: &RouteArgs) -> bool {
    match odoo_http::root::request_opt() {
        Some(req) => match _is_mail_fetch_readonly(&req) {
            Ok(readonly) => readonly,
            // the Python lambda would raise; the port answers "writable" so
            // the dispatcher runs the regular access path (see the status
            // file)
            Err(_) => false,
        },
        None => false,
    }
}

/// `StoreController._is_mail_fetch_readonly(self)` (store.py:28).
fn _is_mail_fetch_readonly(req: &Request) -> OdooResult<bool> {
    if req.method().as_str() == "OPTIONS" {
        // CORS preflight request has an empty body, nothing to parse
        return Ok(true);
    }
    let fetch_params = fetch_params_of(&req.get_json_data()?);
    fetch_readonly(&fetch_params)
}

/// `store_handler_registry.is_fetch_readonly(fetch_params)` (store.py:33):
/// the registry singleton of `tools/store_handler`, which this unit crate
/// does not compile (the `tools.rs` aggregator belongs to the integrator) —
/// the seam waits for integration.
fn fetch_readonly(_fetch_params: &Value) -> OdooResult<bool> {
    todo!(
        "TODO(port): store.py:33 uses mail.tools.store_handler.store_handler_registry \
         .is_fetch_readonly (present in the real crate; unit mail-tls-store_handler)"
    )
}

/// `request.get_json_data().get("params", {}).get("fetch_params", [])` — the
/// fetch params of a JSON-RPC body, the empty list on either missing key.
fn fetch_params_of(json: &Value) -> Value {
    json.get("params")
        .cloned()
        .unwrap_or_else(|| v!({}))
        .get("fetch_params")
        .cloned()
        .unwrap_or_else(|| v!([]))
}

/// `StoreController._process_request_loop(self, store, fetch_params)`
/// (store.py:35): `store_handler_registry.execute_for_user(self, store,
/// fetch_params)` — the dispatch of the tools unit, which itself carries the
/// `todo!()` until the store-controller convention is wired; the unit crate
/// does not compile `tools/store_handler` (see `fetch_readonly`).
async fn _process_request_loop(
    _env: &Environment,
    _store: &StoreHandle,
    _fetch_params: &Value,
) -> OdooResult<()> {
    let _controller = Controller;
    todo!(
        "TODO(port): store.py:36 uses mail.tools.store_handler.store_handler_registry \
         .execute_for_user(self, store, fetch_params) (present in the real crate; \
         unit mail-tls-store_handler)"
    )
}

/// The routes of `store.py`.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    // @mail_route("/mail/store", methods=["POST"], type="jsonrpc", auth="public",
    //             readonly=lambda self, *_: self._is_mail_fetch_readonly())
    let mut stored = make_route(
        &["/mail/store"],
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("methods", ["POST"])
            .set_option("auth", "public")
            .set_option("readonly", mail_fetch_readonly as ReadonlyDyn),
        Some(&["fetch_params", "context"]),
        "<function odoo.addons.mail.controllers.store.StoreController.mail_store>",
        endpoint_of(|req: &Request, args: RouteArgs| Box::pin(async move { mail_store(req, args).await })),
    );
    routes.push(mail_route(stored.remove(0)));
    routes
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_http::routing_map::{Auth, Readonly, RouteType};

    /// The route against the Python decorator: type jsonrpc, public, and the
    /// callable readonly.
    #[test]
    fn defs_route_metadata() {
        let routes = defs();
        assert_eq!(routes.len(), 1);
        let route = &routes[0];
        assert_eq!(route.path, "/mail/store");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.type_, RouteType::JsonRpc));
        assert!(matches!(route.auth, Auth::Public));
        assert!(matches!(route.readonly, Readonly::Dynamic(_)));
    }

    /// `request.get_json_data().get("params", {}).get("fetch_params", [])`:
    /// the fetch params of the JSON-RPC bodies.
    #[test]
    fn fetch_params_navigation() {
        let body = v!({"jsonrpc": "2.0", "params": v!({"fetch_params": v!(["store_x"])})});
        assert_eq!(fetch_params_of(&body), v!(["store_x"]));
        // a body without fetch_params at all is the empty list
        assert_eq!(fetch_params_of(&v!({"params": v!({})})), v!([]));
        // a body without params at all too
        assert_eq!(fetch_params_of(&v!({})), v!([]));
    }

    /// The readonly decision of a fetch: the OPTIONS preflight shortcut is
    /// the request-level check; the registry decision itself is the seam of
    /// `fetch_readonly` (the tools module is not compiled into the unit).
    #[test]
    fn fetch_readonly_seams() {
        // `fetch_params_of` is the pure navigation `_is_mail_fetch_readonly`
        // feeds the registry with
        let body = v!({"params": v!({"fetch_params": v!(["store_x", v!(["store_y", v!({}), 3])])})});
        let fetch_params = fetch_params_of(&body);
        assert_eq!(fetch_params.as_slice().map(<[Value]>::len), Some(2));
        // `Controller` is the stand-in the registry dispatch receives
        let _controller = Controller;
    }
}
