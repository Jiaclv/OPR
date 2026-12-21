//! Port of `odoo/addons/web/controllers: utils.py, session.py, home.py,
//! webmanifest.py` (unit web-ctl-session).
//!
//! One Rust module per Python file under [`session/`], each one exporting its
//! routes through `defs()`; this file concatenates them in the Python file
//! order (utils.py carries no route, then session.py, home.py,
//! webmanifest.py) and carries the helpers the submodules share.
//!
//! The helpers of `utils.py` (`clean_action`, `generate_views`,
//! `get_action_triples`, ...) are re-exported here: other controller units of
//! `web` call them (dataset.py, webclient.py, json.py do in Python).
//!
//! STATUS: partial — the QWeb renders (`web.webclient_bootstrap`, `web.login`,
//! ...), `babel.messages.pofile.read_po`, `modules.Manifest.for_addon` and
//! `mimetypes.guess_type` are `todo!()` at their call site and listed in
//! `porting/status/web-ctl-session.md`.

/// Wrap one async handler into the boxed [`odoo_http::routing_map::Handler`]
/// shape of the routing map. (The `http_route!` macro belongs to unit
/// http-routing; this is the closure form it expands to — docs/HTTP_DESIGN.md
/// §3. The paths are written out because a `macro_rules!` expansion resolves
/// its names at the call site, and the macro must be defined before the
/// module declarations below to be in their textual scope.)
macro_rules! http_handler {
    ($name:ident) => {{
        let handler: odoo_http::routing_map::Handler = std::sync::Arc::new(
            |req: &odoo_http::requestlib::Request, args: odoo_http::routing_map::RouteArgs| {
                Box::pin(async move { $name(req, args).await })
            },
        );
        handler
    }};
}

#[path = "session/utils.rs"]
pub mod utils;
#[path = "session/session.rs"]
pub mod session;
#[path = "session/home.rs"]
pub mod home;
#[path = "session/webmanifest.rs"]
pub mod webmanifest;

use std::future::Future;
use std::pin::Pin;

use odoo::prelude::*;
use odoo_http::requestlib::{json_dumps, Request};
use odoo_http::response::{Response, ResponseBody};
use odoo_http::routing_map::Route;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

/// The helpers the other controller units import (`controllers/utils.py`).
pub use utils::{
    _get_login_redirect_url, _local_web_translations, clean_action, ensure_db, generate_views,
    get_action, get_action_triples, is_user_internal, og_title_from_path,
};

/// Every route of the unit, in the order of the Python files (`utils.py` has
/// no `@route`).
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    routes.extend(session::defs());
    routes.extend(home::defs());
    routes.extend(webmanifest::defs());
    routes
}

//
// The helpers the controller submodules share.
//

//
// The `Records` methods that live in the ORM files this unit's odoo-orm shim
// does not include (`models_search.rs`, `models_recordset.rs`). The bodies
// are the `todo!`, exactly like any other missing-dependency gap.
//
// NOTE(integrator): replace the bodies with the real methods once the ORM
// search/read units are committed (`recs.search(...)`, `recs.exists()`,
// `recs.filtered(...)`, `recs.mapped(...)`) and drop these seams.
//

/// `Records.search(domain, offset=0, limit=None, order=None)` (unit orm-search).
pub(crate) async fn records_search(
    recs: &Records,
    domain: Value,
    offset: i64,
    limit: Option<i64>,
    order: Option<&str>,
) -> OdooResult<Records> {
    let _ = (recs, domain, offset, limit, order);
    todo!("TODO(port): utils.py:187 uses Records.search (unit orm-search; the web-ctl-session shim has no models_search)")
}

/// `Records.exists()` (unit orm-search).
pub(crate) async fn records_exists(recs: &Records) -> OdooResult<Records> {
    let _ = recs;
    todo!("TODO(port): utils.py:177 uses Records.exists (unit orm-search; the web-ctl-session shim has no models_search)")
}

/// `Records.filtered(func)` (unit orm-read): an async `bool` per record, the
/// ids kept in recordset order.
pub(crate) async fn records_filtered(
    recs: &Records,
    func: impl for<'a> Fn(&'a Records) -> Pin<Box<dyn Future<Output = OdooResult<bool>> + Send + 'a>>,
) -> OdooResult<Records> {
    let _ = (recs, func);
    todo!("TODO(port): webmanifest.py:28 uses Records.filtered (unit orm-read; the web-ctl-session shim has no models_recordset)")
}

/// `Records.mapped(func)` (unit orm-read).
pub(crate) async fn records_mapped(recs: &Records, func: &str) -> OdooResult<Vec<Value>> {
    let _ = (recs, func);
    todo!("TODO(port): webmanifest.py:32 uses Records.mapped (unit orm-read; the web-ctl-session shim has no models_recordset)")
}

/// What a model call returned (`Ret` -> `Value`), for the dynamic calls: a
/// `None` becomes `null` and a recordset becomes its ids (the RPC
/// serialization convention, docs/ORM_DESIGN.md §5).
pub(crate) fn ret_value(ret: Ret) -> OdooResult<Value> {
    Ok(match ret {
        Ret::None => null,
        Ret::Value(value) => value,
        Ret::Records(records) => {
            Value::from(records.ids().iter().map(Id::to_value).collect::<Vec<_>>())
        }
    })
}

/// What a model call returned when Python expects a dict.
pub(crate) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    ret_value(ret)?
        .as_object()
        .cloned()
        .ok_or_else(|| OdooError::internal(format!("{what} did not return a dict")))
}

/// The recordset carried by a model-call result (`Records::call` returns a
/// `Ret`; the dynamic `Value` shape cannot hold a recordset).
pub(crate) fn ret_records(ret: Ret) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        Ret::Value(value) => Err(OdooError::internal(format!(
            "expected a recordset from the model call, got {} ({value})",
            value.type_name()
        ))),
        Ret::None => Err(OdooError::internal(
            "expected a recordset from the model call, got None",
        )),
    }
}

/// A `type='jsonrpc'` route returns a plain value in Python; the port's
/// handlers return a `Response`, so the result is serialized here (the
/// JSON-RPC envelope itself is applied by the dispatcher — docs/HTTP_DESIGN.md
/// §3). This is `Request::make_json_response` for a caller-provided empty
/// header set: the Content-Length is the byte length of the serialized JSON
/// and the content type `application/json; charset=utf-8`.
pub(crate) fn jsonrpc_result(req: &Request, result: &Value) -> OdooResult<Response> {
    let _ = req;
    let data = json_dumps(result);
    let mut response = Response::new(data);
    let length = response.data().map(|data| data.len()).unwrap_or(0);
    response.headers_mut().insert(
        "content-length",
        length
            .to_string()
            .parse()
            .map_err(|e| OdooError::internal(format!("invalid Content-Length: {e}")))?,
    );
    response.headers_mut().insert(
        "content-type",
        "application/json; charset=utf-8"
            .parse()
            .map_err(|e| OdooError::internal(format!("invalid Content-Type: {e}")))?,
    );
    Ok(response)
}

/// The `TypeError` of a missing required argument (the Python function
/// binding raises one when the params do not carry the parameter).
pub(crate) fn missing_argument(fname: &str, name: &str) -> OdooError {
    OdooError::internal(format!("{fname}() missing 1 required positional argument: '{name}'"))
}

/// A required argument of a handler (`**kw` of the Python method).
pub(crate) fn required_kw<'a>(params: &'a Object, name: &str, fname: &str) -> OdooResult<&'a Value> {
    params.get(name).ok_or_else(|| missing_argument(fname, name))
}

/// A required `str` argument.
pub(crate) fn required_string(params: &Object, name: &str, fname: &str) -> OdooResult<String> {
    String::from_value(required_kw(params, name, fname)?)
}

/// The header pairs of a response body (`name`, `value`), inserted the way
/// `response.headers[name] = value` does in Python. The port carries no
/// `http` crate dependency, so the `HeaderValue` type stays inferred.
#[cfg(test)]
pub(crate) fn response_with_headers(
    data: impl Into<ResponseBody>,
    headers: &[(&'static str, &str)],
) -> OdooResult<Response> {
    let mut response = Response::new(data);
    for (name, value) in headers {
        let value = value
            .parse()
            .map_err(|e| OdooError::internal(format!("invalid header {name:?}: {e}")))?;
        response.headers_mut().insert(*name, value);
    }
    Ok(response)
}

/// `request.make_response(data, headers=[...], status=200)` with header
/// pairs (`name`, `value`). The port carries no `http` crate dependency, so
/// the empty header map of a fresh `Response` (`into_parts`) stands in for
/// `HeaderMap()`.
pub(crate) async fn make_response_with_headers(
    req: &Request,
    data: impl Into<ResponseBody>,
    headers: &[(&'static str, &str)],
    status: u16,
) -> OdooResult<Response> {
    let (_, mut map, _) = Response::new(ResponseBody::Empty).into_parts();
    for (name, value) in headers {
        let value = value
            .parse()
            .map_err(|e| OdooError::internal(format!("invalid header {name:?}: {e}")))?;
        map.insert(*name, value);
    }
    req.make_response(data, map, None, status).await
}

/// `request.make_json_response(data, headers=[...])` with header pairs.
pub(crate) async fn make_json_response_with_headers(
    req: &Request,
    data: &Value,
    headers: &[(&'static str, &str)],
) -> OdooResult<Response> {
    let (_, mut map, _) = Response::new(ResponseBody::Empty).into_parts();
    for (name, value) in headers {
        let value = value
            .parse()
            .map_err(|e| OdooError::internal(format!("invalid header {name:?}: {e}")))?;
        map.insert(*name, value);
    }
    req.make_json_response(data, map, None, 200).await
}

/// `request.render(template, qcontext, lazy=True)`: the lazy QWeb render of
/// the controllers that answer with a template page.
///
/// NOTE(integrator): this is a seam, not a re-implementation —
/// `Request::render`'s future is not `Send` (http-core's `Response::render`
/// holds `&Response` across its await while `ResponseBody` carries an axum
/// body that is `!Sync`), so a `Handler` future cannot call it yet. Replace
/// this body with `req.render(template, qcontext, true).await` once
/// http-core's render is `Send` (and works, once ir.qweb exists).
pub(crate) async fn render_template(req: &Request, template: &str, qcontext: Option<Object>) -> OdooResult<Response> {
    let _ = (req, template, qcontext);
    todo!("TODO(port): request.render (http-core's Response::render future is not Send; waits for the ir.qweb engine)")
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_http::routing_map::{Auth, Readonly, RouteType};

    /// The route table of the unit: every `@route` of the three Python files,
    /// in file and declaration order (path, methods, type, auth, readonly).
    #[test]
    fn test_defs_route_table() {
        let routes = defs();
        // (path, methods, type, auth, readonly); `methods=[]` means "all
        // methods" (the Python `methods=None`).
        let expected: &[(&str, &[&str], RouteType, Auth, bool)] = &[
            // session.py — Session
            ("/web/session/get_session_info", &[], RouteType::JsonRpc, Auth::User, true),
            ("/web/session/authenticate", &[], RouteType::JsonRpc, Auth::None, false),
            ("/web/session/modules", &[], RouteType::JsonRpc, Auth::User, true),
            ("/web/session/check", &[], RouteType::JsonRpc, Auth::User, true),
            ("/web/session/account", &[], RouteType::JsonRpc, Auth::User, true),
            ("/web/session/destroy", &[], RouteType::JsonRpc, Auth::User, true),
            ("/web/session/logout", &["POST"], RouteType::Http, Auth::None, true),
            ("/web/session/identity", &["GET"], RouteType::Http, Auth::User, false),
            ("/web/session/identity/check", &["POST"], RouteType::JsonRpc, Auth::User, false),
            ("/web/session/fingerprint/check", &["POST"], RouteType::Http, Auth::User, false),
            // home.py — Home
            ("/", &[], RouteType::Http, Auth::None, true),
            ("/web", &[], RouteType::Http, Auth::None, false),
            ("/odoo", &[], RouteType::Http, Auth::None, false),
            ("/odoo/<path:subpath>", &[], RouteType::Http, Auth::None, false),
            ("/scoped_app/<path:subpath>", &[], RouteType::Http, Auth::None, false),
            ("/web/webclient/load_menus", &["GET"], RouteType::Http, Auth::User, true),
            ("/web/login", &[], RouteType::Http, Auth::None, false),
            ("/web/login_successful", &[], RouteType::Http, Auth::User, false),
            ("/web/become", &[], RouteType::Http, Auth::User, true),
            ("/web/cloc", &[], RouteType::JsonRpc, Auth::User, false),
            ("/web/health", &[], RouteType::Http, Auth::None, true),
            ("/robots.txt", &[], RouteType::Http, Auth::None, true),
            // webmanifest.py — WebManifest
            ("/web/manifest.webmanifest", &["GET"], RouteType::Http, Auth::Public, true),
            ("/web/service-worker.js", &["GET"], RouteType::Http, Auth::Public, true),
            ("/odoo/offline", &["GET"], RouteType::Http, Auth::Public, true),
            ("/scoped_app", &["GET"], RouteType::Http, Auth::Public, false),
            ("/scoped_app_icon_png", &["GET"], RouteType::Http, Auth::Public, false),
            ("/web/manifest.scoped_app_manifest", &["GET"], RouteType::Http, Auth::Public, false),
        ];
        assert_eq!(routes.len(), expected.len(), "the route table changed");
        for (route, (path, methods, type_, auth, readonly)) in routes.iter().zip(expected) {
            assert_eq!(route.path, *path, "path out of order");
            assert_eq!(route.methods, *methods, "methods of {path}");
            assert_eq!(route.type_, *type_, "type of {path}");
            assert_eq!(route.auth, *auth, "auth of {path}");
            let route_readonly = match route.readonly {
                Readonly::Fixed(value) => value,
                Readonly::Dynamic(_) => false,
            };
            assert_eq!(route_readonly, *readonly, "readonly of {path}");
        }
    }

    /// The dynamic readonly of home.py (`_web_client_readonly`): the four
    /// web_client paths carry the callable, nothing else does.
    #[test]
    fn test_web_client_readonly_routes() {
        let routes = defs();
        let dynamic: Vec<&str> = routes
            .iter()
            .filter(|route| matches!(route.readonly, Readonly::Dynamic(_)))
            .map(|route| route.path)
            .collect();
        assert_eq!(dynamic, vec!["/web", "/odoo", "/odoo/<path:subpath>", "/scoped_app/<path:subpath>"]);
    }

    /// The extra routing of the decorators (`sitemap`, `check_identity`,
    /// `website`, `list_as_website_content`).
    #[test]
    fn test_routing_extras() {
        let routes = defs();
        let mut by_path = std::collections::HashMap::new();
        for route in &routes {
            by_path.insert(route.path, route);
        }
        let sitemap = |path: &str| by_path.get(path).unwrap().routing.get("sitemap").map(Value::is_truthy);
        assert_eq!(sitemap("/web/session/identity"), Some(false));
        assert_eq!(sitemap("/web/login_successful"), Some(false));
        assert_eq!(sitemap("/web/become"), Some(false));
        assert_eq!(sitemap("/web/login"), None);
        let check_identity =
            |path: &str| by_path.get(path).unwrap().routing.get("check_identity").map(Value::is_truthy);
        assert_eq!(check_identity("/web/session/identity"), Some(false));
        assert_eq!(check_identity("/web/session/identity/check"), Some(false));
        assert_eq!(check_identity("/web/session/fingerprint/check"), Some(false));
        assert_eq!(check_identity("/web/webclient/load_menus"), Some(false));
        let website = |path: &str| by_path.get(path).unwrap().routing.get("website").map(Value::is_truthy);
        assert_eq!(website("/web/login_successful"), Some(true));
        assert_eq!(website("/web/login"), None);
        // `list_as_website_content=_lt("Login")` — the lazy translation
        // becomes the English source string.
        assert_eq!(
            by_path.get("/web/login").unwrap().routing.get("list_as_website_content").and_then(Value::as_str),
            Some("Login"),
        );
    }

    /// The explicit decorator flags (`csrf`, `save_session`).
    #[test]
    fn test_explicit_routing_flags() {
        let routes = defs();
        let mut by_path = std::collections::HashMap::new();
        for route in &routes {
            by_path.insert(route.path, route);
        }
        assert_eq!(by_path.get("/web/session/fingerprint/check").unwrap().csrf, Some(false));
        assert_eq!(by_path.get("/web/health").unwrap().save_session, Some(false));
        for route in &routes {
            if route.path != "/web/session/fingerprint/check" {
                assert_eq!(route.csrf, None, "csrf of {}", route.path);
            }
            if route.path != "/web/health" {
                assert_eq!(route.save_session, None, "save_session of {}", route.path);
            }
        }
    }

    /// `ret_value`: `None` becomes `null`, a recordset its ids (the RPC
    /// serialization convention).
    #[test]
    fn test_ret_value_shapes() {
        assert!(ret_value(Ret::None).unwrap().is_null());
        assert_eq!(ret_value(Ret::Value(Value::Int(3))).unwrap(), Value::Int(3));
    }

    /// The jsonrpc response shape: the JSON of the value, with the
    /// content-type of `make_json_response`.
    #[test]
    fn test_json_body_shape() {
        let data = json_dumps(&v!({"server_version": "20.0", "active": true}));
        // Python's json.dumps separators (', ' and ': ')
        assert!(data.contains(r#""server_version": "20.0""#), "{data}");
        assert!(data.contains(r#""active": true"#), "{data}");
    }

    /// `response_with_headers` / `make_response_with_headers`: the header
    /// pairs of the text/plain and manifest responses.
    #[test]
    fn test_response_with_headers() {
        let response = response_with_headers("robots", &[("Content-Type", "text/plain")]).unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers().get("Content-Type").unwrap(), "text/plain");

        // `make_response_with_headers` needs a request; the header-map part it
        // builds is exercised through `response_with_headers` here.
        let response = response_with_headers(
            "{}",
            &[("Content-Type", "application/manifest+json"), ("Cache-Control", "no-store")],
        )
        .unwrap();
        assert_eq!(response.headers().get("Content-Type").unwrap(), "application/manifest+json");
        assert_eq!(response.headers().get("Cache-Control").unwrap(), "no-store");
    }

    /// `required_kw`: the `TypeError`-like error for a missing parameter.
    #[test]
    fn test_required_arguments() {
        let params = v!({"fingerprint": "abc"});
        let params = params.as_object().unwrap();
        assert_eq!(required_string(params, "fingerprint", "session_fingerprint_check").unwrap(), "abc");
        assert!(matches!(
            required_string(params, "app_id", "scoped_app"),
            Err(OdooError::Internal(_))
        ));
    }
}
