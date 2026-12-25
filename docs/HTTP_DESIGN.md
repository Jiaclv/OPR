# HTTP design: the contract of `odoo-http`

`odoo/http/*.py` sits on werkzeug (request/response objects, a WSGI application,
routing rules, sessions). The Rust port sits on `axum` / `hyper` / `tower-http` and
the `http` crate's types. This document fixes how the pieces correspond, so that
the units of `odoo-http`, the RPC services of `odoo-service` and the controllers of
every addon agree. As with `docs/ORM_DESIGN.md`: change this file first, then code.

## 1. Crate and modules

`crates/core/odoo-http` (lib `odoo_http`) depends on `odoo`, `odoo-tools`, `odoo-orm`.

| Rust module | Python file | Content |
|---|---|---|
| `root` | `http/__init__.py` | `root_path`, re-exports, `with_request` / `request()` (the Python global `odoo.http.request`) |
| `requestlib` | `http/requestlib.py` | `Request`, `borrow_request`, `fragment_to_query_string`, `is_cors_preflight` |
| `response` | `http/response.py` | `Response`, `FutureResponse` |
| `stream` | `http/stream.py` | `Stream`, `content_disposition` |
| `ws` | — (no Python file: the upgrade plumbing of `http/server.py` + hyper) | websocket protocol upgrades: `UpgradedStream`, `OnUpgrade`, `upgrade_response` (the `/websocket` handshake of the bus addon, §8.1) |
| `facade` | `http/_facade.py` | the helpers that survive without werkzeug proxies (`abort`, `get_response`) |
| `routing_map` | `http/routing_map.py` | `Controller` / `Route` definitions, rule generation, path converters |
| `router` | `http/router.py` | `Application` (the WSGI app → a tower `Service`), `db_list`, `db_filter`, `dispatch_rpc` |
| `dispatcher` | `http/dispatcher.py` | `Dispatcher`, `HttpDispatcher`, `JsonRPCDispatcher`, `Json2Dispatcher`, `serialize_exception`, `conceal_debug_traceback` |
| `session` | `http/session.py` | `Session`, `SessionStore`, `authenticate`, `finalize`, `logout`, `check`, devices |
| `server` | `http/server.py` | the socket server: listeners for `http_port` / `gevent_port`, per-request processing |
| `server_log` | `http/server_log.py` | `http_log` and its helpers |
| `retrying` | `http/retrying.py` | `retrying` (retry loop for serialization failures) |
| `geoip` | `http/geoip.py` | `GeoIP` (needs a MaxMind reader: `todo!()` until one is chosen) |

## 2. The request object

```rust
#[derive(Clone)]
pub struct Request(Arc<RequestInner>);          // cheap handle; interior mutability inside
```

It carries what the Python `Request` carries: the raw HTTP request (`http::Request<Body>`
parts: method, uri, headers, query string, cookies, body bytes), `db`, `session`,
`session_id`, `uid`, `context`, the routing match (`endpoint`: the `Route` and the
bound path arguments), the dispatcher, the environment (`env()` → `odoo_orm::Environment`,
created from the registry of `db`, as in `update_env` / `cr` / `uid` / `context`),
`csrf_token()` / `validate_csrf()`, `get_http_params()`, `get_json_data()`,
`make_response()` / `make_json_response()`, `not_found()`, `redirect()`,
`redirect_query()`, `render()` (QWeb — `todo!()` until the `ir.qweb` engine exists),
`reroute()`, `bearer_readonly`, `best_lang`, `default_context`, `default_lang`.

Python's global `request` (`odoo.http.request`) becomes a task-local:

```rust
odoo_http::root::with_request(req, async move { ... }).await;   // set for the whole call tree
odoo_http::root::request() -> Request;                            // panics outside a request
odoo_http::root::request_opt() -> Option<Request>;
```

so a ported controller reads `request().env()`, `request().session()` exactly where the
Python reads `request.env`.

## 3. Controllers and routes

The contract types live in the files that own them in Python and are written
once, before the units start (they are the read-only includes of `http-core`):

```rust
// routing_map.rs — the Python `Endpoint` of routing_map.py (rule.endpoint)
pub struct RouteArgs { pub path: Object, pub kwargs: Object }   // path arguments + query/form kwargs
pub enum RouteType { Http, JsonRpc, Json2 }                     // type='http' | 'jsonrpc' ('json') | 'json2'
pub enum Auth { None, Public, User, Bearer, Other(&'static str) }
pub enum Readonly { Fixed(bool), Dynamic(fn(&Route, &RouteArgs) -> bool) }
pub type BoxedHandler<'a> = Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>>;
pub type Handler = Arc<dyn for<'a> Fn(&'a Request, RouteArgs) -> BoxedHandler<'a> + Send + Sync>;
pub struct Route {
    pub path: &'static str, pub methods: &'static [&'static str], pub type_: RouteType,
    pub auth: Auth, pub csrf: Option<bool>, pub readonly: Readonly,
    pub save_session: Option<bool>, pub cors: Option<&'static str>,
    pub routing: IndexMap<String, Value>,    // the remaining **routing of http.route
    pub handler: Handler,
}
// dispatcher.rs
pub trait Dispatcher: Send + Sync { routing_type, mimetypes, is_compatible_with(&Request),
    pre_dispatch(&Request, &Route, &RouteArgs), dispatch(&Request, &Route, RouteArgs) -> Response,
    post_dispatch(&Request, Response) -> Response, handle_error(&Request, OdooError) -> Response }  // boxed Send futures
// session.rs
pub struct Session(pub Object);            // the dict subclass with typed accessors
```

A controller method is a function returning its boxed future, wrapped in the
`Handler` closure shape by `http_route!`, the HTTP counterpart of the ORM's
`method!`:

```rust
http_route! {
    /// List databases.  (docstring)
    async fn list_databases(req: &Request, args: RouteArgs) -> OdooResult<Response> {
        ...
        Ok(req.make_response(&[...]).await?)
    }
}

// in the addon crate: next to `addon() -> AddonDef`
pub fn routes() -> Vec<Route> {
    vec![Route { path: "/web/database/list", methods: &["POST"], type_: RouteType::JsonRpc, auth: Auth::None,
                 csrf: Some(false), readonly: Readonly::Fixed(false), save_session: None, cors: None,
                 routing: IndexMap::new(), handler: list_databases }]
}
```

`crates/odoo-addons` (generated) concatenates the `routes()` of every addon.
`routing_map.rs` ports `route`, `_generate_routing_rules` and
`_check_and_complete_route_definition` on top of this: the merging of the
`@route` arguments along a controller's override chain (a later addon's `Route`
with the same path and method extends the earlier one), path converters
(`<int:id>`, `<string:name>`, `<path:rest>`, `<model:pattern>`, `<lang>`),
conflict detection, and the rule table per routing map (`nodb` routes and the
routes of the installed modules of a database). Matching a request yields the
`Route` plus its `RouteArgs`, or "not found".

## 4. The application

`router.rs::Application` is the Python WSGI application; in Rust it is a tower
`Service<Request<Body>, Response = Response<BoxBody>, Error = Infallible>` installed as the
`fallback` of the top-level `axum::Router`. Its `__call__` is ported step by step:
`initialize` (root path, static path), `serve_static`, `serve_nodb`, `serve_db`,
`_set_session_and_dbname`, `_set_request_dispatcher`, dispatcher `pre_dispatch` /
`dispatch` / `post_dispatch`, `_update_served_exception`, `_serve_ir_http_fallback`
(the `ir.http` model of the `base` addon — reached through `request().env().model("ir.http")`),
`set_csp`. `db_list`, `db_filter` and `dispatch_rpc` are ported as functions.

## 5. Dispatchers

```rust
pub trait Dispatcher: Send + Sync {
    fn name(&self) -> &'static str;
    fn is_compatible_with(&self, req: &Request) -> bool;
    async fn pre_dispatch(&self, req: &mut Request) -> OdooResult<()>;
    async fn dispatch(&self, req: &mut Request, args: RouteArgs) -> OdooResult<Response>;
    async fn post_dispatch(&self, req: &mut Request, response: Response) -> OdooResult<Response>;
    async fn handle_error(&self, req: &mut Request, error: OdooError) -> OdooResult<Response>;
}
```

`HttpDispatcher`, `JsonRPCDispatcher` and `Json2Dispatcher` are ported from the
Python classes, including the JSON-RPC envelope (`{"jsonrpc": "2.0", "id": …,
"result": …}` / `{"error": {"code", "message", "data"}}`), `serialize_exception`
and `conceal_debug_traceback`.

## 6. RPC entry points and the crates above

`dispatch_rpc(service, method, args)` must call `odoo.service.common`,
`odoo.service.model` and `odoo.service.db`, which live in `odoo-service` — a crate
*above* `odoo-http`. The cycle is cut with a hook, exactly like the ORM's module
loader:

```rust
pub trait RpcServices: Send + Sync {
    async fn call(&self, service: &str, method: &str, args: &[Value]) -> OdooResult<Value>;
}
odoo_http::router::set_rpc_services(Arc<dyn RpcServices>);   // once, at server start
```

`JsonRPCDispatcher::dispatch` reads `service` / `method` / `args` / `kwargs` from
the request and calls the hook. The hook also serves `/xmlrpc/<version>/<service>`
if that route is kept.

## 7. Sessions

`Session` is an ordered map (`Object`) with the typed accessors of the Python
class (`uid`, `db`, `login`, `context`, `debug`, `session_token`). `SessionStore`
is the filesystem store of the Python file (one JSON file per session id under
`config.session_dir`, `shelve` replaced by JSON): `generate_key`, `is_valid_session_id`,
`new`, `save`, `delete`, `get`, `rotate`, `vacuum`, `delete_old_sessions`, `refresh`.
`authenticate`, `finalize`, `logout`, `touch`, `check` and the device-fingerprint
helpers are ported as they are; they call `res.users` and `res.device` through
`request().env().model("res.users").call(...)`.

## 8. Response and streams

`Response` is the port's own type (`status`, `headers: HeaderMap`, `body: Body`), with
the Python methods `load` (from status / data / headers / cookies tuples),
`set_default`, `is_qweb`, `render`, `flatten`, `set_cookie`; `IntoResponse` for
axum. `Stream` serves files with `Range` support and `content_disposition`
(`tokio::fs` + `tokio_util::io::ReaderStream`).

### 8.1 Websocket upgrades (`ws`)

The `/websocket` handshake of the bus addon
(`addons/bus/websocket.py`, `WebsocketConnectionHandler.open_connection`,
834-876) returns a 101 `Response` whose `call_on_close` callback serves the
websocket session on the raw connection (`environ['socket']`,
http/server.py:165, bus websocket.py:853). The port carries that on
`odoo_http::ws`, with hyper's upgrade mechanism doing the protocol switch:

- `ws::upgrade_response(headers, on_upgrade) -> OdooResult<Response>` — the
  handler computes the handshake headers (`Upgrade: websocket`,
  `Connection: Upgrade`, `Sec-WebSocket-Accept` — RFC 6455 4.2.2:
  `base64(sha1(sec-websocket-key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"))`,
  exactly what `_get_handshake_response` at bus websocket.py:879-899 does)
  and gets back the 101 `Response` plus the callback. The error stands for
  the Python `KeyError` on `environ['socket']`, re-raised as `RuntimeError`
  (bus websocket.py:869-871): the request carries no pending upgrade.
- `ws::OnUpgrade = Arc<dyn Fn(UpgradedStream) -> BoxFuture<'static, ()> +
  Send + Sync>` — the `response.call_on_close(lambda:
  cls._serve_forever(...))` of the Python code; the port runs it in its own
  task once the 101 head was written (the `wsgi_response.close()` of the
  `h11.SWITCHED_PROTOCOL` branch, server.py:275-276). A failed upgrade ends
  the task with a warning.
- `ws::UpgradedStream` — the upgraded connection (hyper's
  `hyper::upgrade::Upgraded` wrapped): the byte pipe the websocket frames of
  the `Websocket` class go through (bus websocket.py:194), as a
  `tokio::io::AsyncRead + AsyncWrite`, with `peer()` for the client address
  (`getpeername()`). The bytes hyper read ahead of the handshake (the
  `prelude` of the Python `Websocket`, server.py:166) are replayed first, so
  the callback takes no prelude argument.

The handshake validation itself (`_assert_handshake_validity`, bus
websocket.py:922-954) and the session save (websocket.py:866-867) stay with
the caller, as in Python. A bus handler shape:

```ignore
let mut headers = HeaderMap::new();
headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
headers.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
headers.insert(header::SEC_WEBSOCKET_ACCEPT, accept.try_into()?); // RFC 6455 4.2.2
let response = odoo_http::ws::upgrade_response(headers, Arc::new(move |stream| {
    Box::pin(async move { Websocket::new(stream, db, version).serve_forever().await })
}))?;
// session_store().save(request.session) like websocket.py:866-867, then return
```

## 9. Server

`server.py` is a gevent base server (`HTTPSocket`); the Rust port listens with
`tokio::net::TcpListener` on `http_port` and serves the `Application` through
`axum::serve`, behind `tower_http` layers (compression, trace). The
per-request steps of `HTTPSocket.process_request` (logging via
`server_log::http_log`, limits, the `HTTPBodyReader` size limits) are ported
where they apply; gevent-specific code (coroutine pools, `gevent.spawn`) is
Dropped and listed.

The connections are served with HTTP upgrades enabled (`with_upgrades()` on
the hyper http1 connections of `HTTPSocket::process_request`;
`axum::serve` uses `serve_connection_with_upgrades` on its own): after a 101
response hyper hands the raw connection over and the upgrade callback of
§8.1 runs in its own task — the port of the `h11.SWITCHED_PROTOCOL` branch of
`HTTPSocket.process_request` (server.py:263-278). Like the Python threaded
server (which puts `environ['socket']` in the environ of the
non-preforked mode, server.py:163-166), the websockets live on the ordinary
`http_port` connections; there is no `gevent_port` listener of its own.

## 10. Units

1. `http-core` — `root`, `requestlib`, `response`, `stream`, `facade`.
2. `http-routing` — `routing_map`, `router`.
3. `http-dispatch` — `dispatcher`, `retrying`, `server_log`.
4. `http-session` — `session`, `geoip`.
5. `http-server` — `server` (and the `main` wiring of the binary, in `odoo-server`).

All depend on the ORM foundation (`Environment`, `Records`) through the unit
crate's shim; `http-core` is built on by the others, so it goes first. The
contract types of §3 (`Route`, `Dispatcher`, `Session`) stand in the files of
units 2–4 from the start and are compiled read-only into every unit: `Request`
stores them. In Python the dispatcher holds a weak reference to its request
and the request holds the dispatcher; the port passes `&Request` to every
dispatcher step instead.

## 11. Deliberate differences

- No werkzeug: its request/response classes are the `http` crate's types plus our
  own `Request` / `Response`; the proxy classes of `_facade.py` have no purpose.
- No global mutable `request`: a task-local set by `with_request` at the door of
  the application.
- Controllers are data (`Route`): an addon exports `routes() -> Vec<Route>` next
  to `addon() -> AddonDef` (the `AddonDef` of `odoo-orm` cannot name
  `odoo-http` types), not classes discovered by import; the override chain of a
  controller is rebuilt by the routing map from the routes of the installed
  modules.
- WSGI middleware (`SharedDataMiddleware`, `ProxyFix`, werkzeug `DebuggedApplication`)
  are Dropped; what they did (static files, proxy headers, the debugger) is either
  ported into `Application` or listed as missing.
