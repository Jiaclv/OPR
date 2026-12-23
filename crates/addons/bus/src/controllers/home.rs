//! Port of `odoo/addons/bus/controllers: home.py (38), main.py (13),
//! websocket.py (72)` (unit bus-ctl-home).
//!
//! `home.py` overrides the `web` addon's `Home` controller: the port's
//! controllers are data ([`odoo_http::routing_map::Route`]), so the
//! `_login_redirect` helper override is a plain function the `web` port calls
//! (see "For the integrator" in the status file). The websocket server
//! (`WebsocketConnectionHandler`, unit bus-tls-websocket) and the notification
//! batches (unit bus-tls-notifications) stay `todo!()` seams.
//!
//! The header values of the `health` route are built through `TryFrom<&str>`
//! inference (`HeaderValue` has no `From<&str>`, and the `http` crate is not a
//! dependency of this unit crate — see the status file).

use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::Arc;

use odoo::prelude::*;
use odoo::tokens::from_token;
use odoo_orm::method::Ret;
use odoo_orm::records::ContextReplace;
use odoo_orm::utils::SUPERUSER_ID;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{route, Handler, Route, RouteArgs, RoutingOpts};
use odoo_tools::misc::hash::py_json_dumps;

// `web.controllers.home.Home` (`from odoo.addons.web.controllers.home import
// Home as WebHome`) — the routes of the parent controller are the unit
// web-ctl-session's; the override below only wraps `_login_redirect`.

/// `ipaddress.ip_address(addr).is_private` (home.py:13) — the composition of
/// the std address flags; Python's list is longer (0.0.0.0/8, 192.0.0.0/29,
/// 198.18.0.0/15, 2001:db8::/32, ...), the ranges that matter for a login
/// warning are covered (see the status file).
fn ip_is_private(addr: &str) -> OdooResult<bool> {
    let ip: IpAddr = addr
        .parse()
        .map_err(|_| OdooError::internal(format!("'{addr}' does not appear to be an IPv4 or IPv6 address")))?;
    Ok(match ip {
        IpAddr::V4(v4) => {
            v4.is_private() || v4.is_loopback() || v4.is_link_local() || v4.is_unspecified() || v4.is_broadcast()
        }
        IpAddr::V6(v6) => {
            let octets = v6.octets();
            v6.is_loopback()
                || v6.is_unspecified()
                // fc00::/7 unique local
                || (octets[0] & 0xfe) == 0xfc
                // fe80::/10 link local
                || (octets[0] == 0xfe && (octets[1] & 0xc0) == 0x80)
        }
    })
}

/// `_admin_password_warn(uid)` (home.py:10): warn the admin logging in with
/// the default password from a public address.
pub async fn _admin_password_warn(req: &Request, uid: i64) -> OdooResult<()> {
    // Python: `request.params['password'] != 'admin'` — a KeyError when the
    // dispatcher set no params.
    let params = req.params().ok_or_else(|| OdooError::internal("no params on this request"))?;
    if !params.req("password")?.py_eq(&v!("admin")) {
        return Ok(());
    }
    let Some(remote_addr) = req.remote_addr() else {
        // Python: `ipaddress.ip_address(None)` raises a ValueError
        return Err(OdooError::internal("None does not appear to be an IPv4 or IPv6 address"));
    };
    if ip_is_private(&remote_addr)? {
        return Ok(());
    }
    let env = req.env()?.derived(Some(SUPERUSER_ID), None, Some(true))?;
    let admin = env
        .ref_("base.user_admin", true)
        .await?
        .ok_or_else(|| OdooError::internal("base.user_admin not found"))?;
    if uid != admin.id()?.as_i64().unwrap_or(0) {
        return Ok(());
    }
    let has_demo = env
        .model("ir.module.module")
        .search_count(&v!([v!(["demo", "=", true])]), None)
        .await?
        != 0;
    if has_demo {
        return Ok(());
    }
    // Python: `admin.with_context(request.env(user=uid)["res.users"].context_get())`
    let user_env = req.env()?.derived(Some(uid), None, None)?;
    let context = match user_env.model("res.users").call("context_get", &[], &Object::new()).await? {
        Ret::Value(Value::Object(context)) => context,
        _ => return Err(OdooError::internal("res.users.context_get did not return a dict")),
    };
    let admin = admin.with_context(ContextReplace(context));
    admin
        .call(
            "_bus_send",
            &[
                v!("simple_notification"),
                v!({
                    "type": "danger",
                    "message": "Your password is the default (admin)! If this system is exposed to untrusted users it is important to change it immediately for security reasons. I will keep nagging you about it!",
                    "sticky": true,
                }),
            ],
            &Object::new(),
        )
        .await?;
    Ok(())
}

/// The `_login_redirect` override of `class Home(WebHome)` (home.py:34).
pub async fn _login_redirect(req: &Request, uid: i64, redirect: Option<&str>) -> OdooResult<Response> {
    if req.params().and_then(|params| params.get("login_success").cloned()).unwrap_or(null).is_truthy() {
        _admin_password_warn(req, uid).await?;
    }
    // Python: `return super()._login_redirect(uid, redirect)` — the routes of
    // the parent controller are the unit web-ctl-session's.
    let _ = redirect;
    todo!("TODO(port): home.py:38 uses web.controllers.home.Home._login_redirect (unit web-ctl-session)")
}

// ---------------------------------------------------------------------------
// BusController (main.py:8-13)
// ---------------------------------------------------------------------------

/// The endpoint of one `@route` method, as a [`Handler`]: the plain wrapper
/// the `http_route!` macro builds around an `async fn(req, args)` body.
fn endpoint_of(
    body: for<'a> fn(&'a Request, RouteArgs) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>>,
) -> Handler {
    Arc::new(body)
}

/// The `route` decorator with its `route_wrapper`, by hand: the `log` crate
/// the `http_route!` macro needs is not a dependency of this unit crate, so
/// the kwargs filter of the wrapper is inlined here and the `Route` is built
/// with the shim's own [`route`] (the sanitization of the decorator).
///
/// `accepted` is the parameter list of the Python method
/// (`filter_kwargs(endpoint, params)`): `None` for a method taking a `**kw`
/// (everything is kept), `Some(&[])` for a method taking no parameter at all
/// (everything is dropped with the warning).
fn make_route(
    path: &'static str,
    routing: RoutingOpts,
    accepted: Option<&'static [&'static str]>,
    fname: &'static str,
    endpoint: Handler,
) -> Vec<Route> {
    let handler: Handler = Arc::new(move |req: &Request, mut args: RouteArgs| {
        if let Some(accepted) = accepted {
            // Python: `params = filter_kwargs(endpoint, params)` — only the
            // declared parameters reach the method, the others are dropped
            // with the route_wrapper warning.
            let mut params_ok = Object::new();
            let mut params_ko: Vec<String> = Vec::new();
            for (key, value) in std::mem::take(&mut args.kwargs) {
                if accepted.contains(&key.as_str()) {
                    params_ok.insert(key, value);
                } else {
                    params_ko.push(key);
                }
            }
            if !params_ko.is_empty() {
                odoo::netsvc::Logger::new("odoo.http")
                    .warning(format!("{fname} called ignoring args {params_ko:?}"));
            }
            args.kwargs = params_ok;
        }
        endpoint(req, args)
    });
    route(&[path], routing, handler)
}

/// The endpoint function of `get_model_definitions` (main.py:10).
fn get_model_definitions_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        // Python: `json.loads(model_names_to_fetch)` — a missing or non-string
        // parameter is the TypeError of the Python call.
        let raw = args
            .kwargs
            .get("model_names_to_fetch")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                OdooError::internal(
                    "get_model_definitions() missing 1 required positional argument: 'model_names_to_fetch'",
                )
            })?;
        let model_names_to_fetch: Value = serde_json::from_str(raw)
            .map_err(|e| OdooError::internal(format!("json.loads(model_names_to_fetch): {e}")))?;
        let definitions = ret_object(
            req.env()?
                .model("ir.model")
                .call("_get_model_definitions", &[model_names_to_fetch], &Object::new())
                .await?,
            "ir.model._get_model_definitions",
        )?;
        // Python: `request.make_response(json.dumps(...))` — the default
        // `json.dumps` separators, and the default (html) content type of
        // `make_response`.
        let body = py_json_dumps(&Value::Object(definitions))?;
        Ok(req.make_response(body, Default::default(), None, 200).await?)
    })
}

/// The `@route('/bus/get_model_definitions', methods=['POST'], type='http',
/// auth='user')` route of `BusController.get_model_definitions`.
fn get_model_definitions() -> Vec<Route> {
    make_route(
        "/bus/get_model_definitions",
        RoutingOpts::new()
            .set_option("type", "http")
            .set_option("methods", ["POST"])
            .set_option("auth", "user"),
        // Python: `def get_model_definitions(self, model_names_to_fetch, **kwargs)`
        None,
        "<function odoo.addons.bus.controllers.main.BusController.get_model_definitions>",
        endpoint_of(get_model_definitions_endpoint),
    )
}

// ---------------------------------------------------------------------------
// WebsocketController (websocket.py:14-72)
// ---------------------------------------------------------------------------

/// The endpoint function of `websocket(version=None)` (websocket.py:16).
///
/// Handle the websocket handshake, upgrade the connection if successful.
///
/// :param version: The version of the WebSocket worker that tries to
///     connect. Connections with an outdated version will result in the
///     websocket being closed. See :attr:`WebsocketConnectionHandler._VERSION`.
fn websocket_endpoint<'a>(
    _req: &'a Request,
    _args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async {
        todo!("TODO(port): websocket.py:24 uses bus.websocket.WebsocketConnectionHandler.open_connection (unit bus-tls-websocket)")
    })
}

/// The `@route('/websocket', type="http", auth="public", cors='*',
/// websocket=True)` route of `WebsocketController.websocket`.
fn websocket() -> Vec<Route> {
    make_route(
        "/websocket",
        RoutingOpts::new()
            .set_option("type", "http")
            .set_option("auth", "public")
            .set_option("cors", "*")
            .set_option("websocket", true),
        Some(&["version"]),
        "<function odoo.addons.bus.controllers.websocket.WebsocketController.websocket>",
        endpoint_of(websocket_endpoint),
    )
}

/// The endpoint function of `health()` (websocket.py:27).
fn health_endpoint<'a>(
    _req: &'a Request,
    _args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        // Python: `data = json.dumps({'status': 'pass'})`
        let data = py_json_dumps(&v!({"status": "pass"}))?;
        // Python: `headers = [('Content-Type', 'application/json'),
        //     ('Cache-Control', 'no-store')]` — `HeaderValue` has no
        // `From<&str>`, so the values go through `TryFrom<&str>`.
        let mut response = Response::with(data, 200, Default::default());
        response
            .headers_mut()
            .insert("Content-Type", "application/json".try_into().expect("valid Content-Type value"));
        response
            .headers_mut()
            .insert("Cache-Control", "no-store".try_into().expect("valid Cache-Control value"));
        Ok(response)
    })
}

/// The `@route('/websocket/health', type='http', auth='none',
/// save_session=False)` route of `WebsocketController.health`.
fn health() -> Vec<Route> {
    make_route(
        "/websocket/health",
        RoutingOpts::new()
            .set_option("type", "http")
            .set_option("auth", "none")
            .set_option("save_session", false),
        // Python: `def health(self)` — no parameter at all
        Some(&[]),
        "<function odoo.addons.bus.controllers.websocket.WebsocketController.health>",
        endpoint_of(health_endpoint),
    )
}

/// `bus.tools.notifications.fetch_bus_notification_batches(cr,
/// channels_by_last_fetched_id, ignore_ids)` (notifications.py:50, unit
/// bus-tls-notifications): the first batch of pending notifications as the
/// `(notifications_by_channel, has_more)` pair — the Python `next(...,
/// NotificationBatch({}, False))` of the controller, i.e. an exhausted
/// iterator yields the empty batch.
async fn first_fetch_bus_notification_batch(
    _cr: &odoo::sql_db::Cursor,
    _channels_by_last: &Value,
) -> OdooResult<(Value, bool)> {
    todo!("TODO(port): websocket.py:45 uses bus.tools.notifications.fetch_bus_notification_batches (unit bus-tls-notifications)")
}

/// The endpoint function of `peek_notifications(channels, last,
/// is_first_poll=False)` (websocket.py:36).
fn peek_notifications_endpoint<'a>(
    req: &'a Request,
    args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let is_first_poll = args.kwargs.get("is_first_poll").map(Value::is_truthy).unwrap_or(false);
        if is_first_poll {
            // Used to detect when the current session is expired.
            let mut session = req.session();
            session.set("is_websocket_session", true);
            req.set_session(session);
        } else if req.session().get("is_websocket_session").is_none() {
            // Python: `raise SessionExpiredException()` — the port maps the
            // exception onto an AccessError carrying the canonical message.
            return Err(odoo_http::session::session_expired(odoo_http::session::SESSION_TOO_OLD));
        }
        let env = req.env()?;
        let subscribe_data = ret_object(
            env.model("ir.websocket")
                .call(
                    "_prepare_subscribe_data",
                    &[
                        args.kwargs.get("channels").cloned().unwrap_or(null),
                        args.kwargs.get("last").cloned().unwrap_or(null),
                    ],
                    &Object::new(),
                )
                .await?,
            "ir.websocket._prepare_subscribe_data",
        )?;
        // Python: `channels = list(subscribe_data['channels'])`
        let channels = subscribe_data.get("channels").cloned().unwrap_or_else(|| v!([]));
        // Python: `notifications_by_channel, has_more_notifications = next(
        //     fetch_bus_notification_batches(request.env.cr,
        //         {subscribe_data['last']: channels}), NotificationBatch({}, False))`
        let mut channels_by_last = Object::new();
        channels_by_last.insert(
            subscribe_data.get("last").map(Value::to_string).unwrap_or_default(),
            channels.clone(),
        );
        let cr = req.cr()?;
        let (notifications_by_channel, has_more_notifications) =
            first_fetch_bus_notification_batch(&cr, &Value::Object(channels_by_last)).await?;
        // Python: `sorted(chain.from_iterable(notifications_by_channel.values()),
        //     key=itemgetter('id'))`
        let mut notifications: Vec<Value> = Vec::new();
        let empty = Object::new();
        for group in notifications_by_channel.as_object().unwrap_or(&empty).values() {
            if let Some(items) = group.as_slice() {
                notifications.extend(items.iter().cloned());
            }
        }
        let id_of = |notification: &Value| notification.get("id").cloned().unwrap_or(null);
        notifications.sort_by(|a, b| id_of(a).py_cmp(&id_of(b)).unwrap_or(std::cmp::Ordering::Equal));
        Ok(req
            .make_json_response(
                &v!({
                    "channels": channels,
                    "notifications": Value::from_vec(notifications),
                    "has_more": has_more_notifications,
                }),
                Default::default(),
                None,
                200,
            )
            .await?)
    })
}

/// The `@route('/websocket/peek_notifications', type='jsonrpc', auth='public',
/// cors='*')` route of `WebsocketController.peek_notifications`.
fn peek_notifications() -> Vec<Route> {
    make_route(
        "/websocket/peek_notifications",
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "public")
            .set_option("cors", "*"),
        Some(&["channels", "last", "is_first_poll"]),
        "<function odoo.addons.bus.controllers.websocket.WebsocketController.peek_notifications>",
        endpoint_of(peek_notifications_endpoint),
    )
}

/// The endpoint function of `on_websocket_closed()` (websocket.py:58).
///
/// Manually notify the closure of a websocket, useful when implementing custom websocket code.
/// This is mainly used by Odoo.sh.
fn on_websocket_closed_endpoint<'a>(
    req: &'a Request,
    _args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let cookies = req.cookies().await;
        req.env()?
            .model("ir.websocket")
            .call("_on_websocket_closed", &[Value::Object(cookies)], &Object::new())
            .await?;
        // Python: the method returns None
        Ok(req.make_json_response(&null, Default::default(), None, 200).await?)
    })
}

/// The `@route("/websocket/on_closed", type="jsonrpc", auth="public",
/// cors="*")` route of `WebsocketController.on_websocket_closed`.
fn on_websocket_closed() -> Vec<Route> {
    make_route(
        "/websocket/on_closed",
        RoutingOpts::new()
            .set_option("type", "jsonrpc")
            .set_option("auth", "public")
            .set_option("cors", "*"),
        // Python: `def on_websocket_closed(self)` — no parameter at all
        Some(&[]),
        "<function odoo.addons.bus.controllers.websocket.WebsocketController.on_websocket_closed>",
        endpoint_of(on_websocket_closed_endpoint),
    )
}

/// `request.env["ir.qweb"]._get_asset_bundle(bundle_name,
/// debug_assets="assets" in request.session.debug)` — the assets bundle
/// object does not cross a dynamic call except as a token, and `bundle.js()`
/// needs the typed `AssetsBundle` of the assets unit.
async fn bundle_js(req: &Request, bundle_name: &str) -> OdooResult<Value> {
    let debug_assets = req
        .session()
        .debug()
        .as_str()
        .is_some_and(|debug| debug.contains("assets")); // Python: `"assets" in request.session.debug`
    let bundle = ret_object(
        req.env()?
            .model("ir.qweb")
            .call("_get_asset_bundle", &[v!(bundle_name)], &vals! {"debug_assets": debug_assets})
            .await?,
        "ir.qweb._get_asset_bundle",
    )?;
    let _ = bundle;
    todo!("TODO(port): websocket.py:71 uses the assets bundle object (bundle.js) — needs the token convention of the assets unit (unit base-assets)")
}

/// The endpoint function of `get_websocket_worker_bundle(v=None)`
/// (websocket.py:64).
///
/// :param str v: Version of the worker, frontend only argument used to
///     prevent new worker versions to be loaded from the browser cache.
fn get_websocket_worker_bundle_endpoint<'a>(
    req: &'a Request,
    _args: RouteArgs,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        let bundle_name = "bus.websocket_worker_assets";
        let source = bundle_js(req, bundle_name).await?;
        // Python: `stream = request.env['ir.binary']._get_stream_from(bundle.js())`
        // then `stream.get_response(content_security_policy=None)` — the
        // `Stream` crosses as a token (`odoo::tokens`).
        let stream_value = ret_value(
            req.env()?.model("ir.binary").call("_get_stream_from", &[source], &Object::new()).await?,
            "ir.binary._get_stream_from",
        )?;
        let stream = from_token::<odoo_http::stream::Stream>(&stream_value)
            .ok_or_else(|| OdooError::internal("ir.binary._get_stream_from did not return a Stream token"))?;
        Ok(stream.get_response(req, None, None, None).await?)
    })
}

/// The `@route('/bus/websocket_worker_bundle', type='http', auth='public',
/// cors='*')` route of `WebsocketController.get_websocket_worker_bundle`.
fn get_websocket_worker_bundle() -> Vec<Route> {
    make_route(
        "/bus/websocket_worker_bundle",
        RoutingOpts::new()
            .set_option("type", "http")
            .set_option("auth", "public")
            .set_option("cors", "*"),
        Some(&["v"]),
        "<function odoo.addons.bus.controllers.websocket.WebsocketController.get_websocket_worker_bundle>",
        endpoint_of(get_websocket_worker_bundle_endpoint),
    )
}

/// The routes of this file, in the order of the Python files (home.py has no
/// `@route`), for `controllers::defs()`.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    // main.py
    routes.extend(get_model_definitions());
    // websocket.py, in the file order
    routes.extend(websocket());
    routes.extend(health());
    routes.extend(peek_notifications());
    routes.extend(on_websocket_closed());
    routes.extend(get_websocket_worker_bundle());
    routes
}

/// What a model call returned as a dict (`Ret` → `Object`), for the dynamic
/// calls of the controllers.
fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret {
        Ret::Value(Value::Object(object)) => Ok(object),
        Ret::Value(other) => {
            Err(OdooError::internal(format!("{what} did not return a dict, got {}", other.type_name())))
        }
        Ret::None => Err(OdooError::internal(format!("{what} returned None, expected a dict"))),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} returned a recordset, expected a dict"))),
    }
}

/// What a model call returned (`Ret` → `Value`), for the dynamic calls whose
/// result is used as a value.
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} returned a recordset, expected a value"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_http::routing_map::{Auth, RouteType};

    /// The routes of the unit, in the Python file order, with their decorator.
    #[test]
    fn defs_route_metadata() {
        let routes = defs();

        let get = |path: &str| routes.iter().find(|route| route.path == path);

        // @route('/bus/get_model_definitions', methods=['POST'], type='http', auth='user')
        let route = get("/bus/get_model_definitions").expect("get_model_definitions route");
        assert_eq!(route.methods, &["POST"]);
        assert!(matches!(route.type_, RouteType::Http));
        assert!(matches!(route.auth, Auth::User));
        assert_eq!(route.cors, None);
        assert!(route.save_session.is_none());

        // @route('/websocket', type="http", auth="public", cors='*', websocket=True)
        let route = get("/websocket").expect("websocket route");
        assert!(route.methods.is_empty());
        assert!(matches!(route.type_, RouteType::Http));
        assert!(matches!(route.auth, Auth::Public));
        assert_eq!(route.cors, Some("*"));
        assert_eq!(route.routing.get("websocket"), Some(&Value::from(true)));

        // @route('/websocket/health', type='http', auth='none', save_session=False)
        let route = get("/websocket/health").expect("health route");
        assert!(matches!(route.type_, RouteType::Http));
        assert!(matches!(route.auth, Auth::None));
        assert_eq!(route.save_session, Some(false));

        // @route('/websocket/peek_notifications', type='jsonrpc', auth='public', cors='*')
        let route = get("/websocket/peek_notifications").expect("peek_notifications route");
        assert!(matches!(route.type_, RouteType::JsonRpc));
        assert!(matches!(route.auth, Auth::Public));
        assert_eq!(route.cors, Some("*"));

        // @route("/websocket/on_closed", type="jsonrpc", auth="public", cors="*")
        let route = get("/websocket/on_closed").expect("on_closed route");
        assert!(matches!(route.type_, RouteType::JsonRpc));
        assert_eq!(route.cors, Some("*"));

        // @route('/bus/websocket_worker_bundle', type='http', auth='public', cors='*')
        let route = get("/bus/websocket_worker_bundle").expect("worker bundle route");
        assert!(matches!(route.type_, RouteType::Http));
        assert!(matches!(route.auth, odoo_http::routing_map::Auth::Public));
        assert_eq!(route.cors, Some("*"));

        // the file order: main.py first, then the websocket.py routes
        let paths: Vec<&str> = routes.iter().map(|route| route.path).collect();
        assert_eq!(
            paths,
            vec![
                "/bus/get_model_definitions",
                "/websocket",
                "/websocket/health",
                "/websocket/peek_notifications",
                "/websocket/on_closed",
                "/bus/websocket_worker_bundle",
            ]
        );
    }

    /// `ipaddress.ip_address(addr).is_private` (home.py:13).
    #[test]
    fn ip_is_private_matches_ipaddress() {
        assert!(ip_is_private("127.0.0.1").unwrap());
        assert!(ip_is_private("10.0.0.5").unwrap());
        assert!(ip_is_private("192.168.1.1").unwrap());
        assert!(ip_is_private("172.16.0.1").unwrap());
        assert!(ip_is_private("169.254.1.1").unwrap());
        assert!(ip_is_private("::1").unwrap());
        assert!(ip_is_private("fe80::1").unwrap());
        assert!(ip_is_private("fd00::1").unwrap());
        assert!(!ip_is_private("8.8.8.8").unwrap());
        assert!(!ip_is_private("2001:4860:4860::8888").unwrap());
        // Python: `ipaddress.ip_address(garbage)` raises a ValueError
        assert!(ip_is_private("not-an-ip").is_err());
        assert!(ip_is_private("").is_err());
    }

    /// The `websocket=True` routing flag of the websocket route.
    #[test]
    fn websocket_flag_is_in_the_routing() {
        let routes = defs();
        let websocket = routes.iter().find(|route| route.path == "/websocket").unwrap();
        assert_eq!(websocket.routing.get("websocket").map(Value::is_truthy), Some(true));
    }
}
