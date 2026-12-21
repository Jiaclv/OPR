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

```rust
pub struct Route {
    pub path: &'static str,                  // '/web/dataset/<string:model>/<string:method>'
    pub methods: &'static [&'static str],    // GET POST ... (default ["GET"])
    pub type_: RouteType,                    // jsonrpc (type='json') | http | json2
    pub auth: Auth,                          // none | public | user | company | portal? (as in Python)
    pub csrf: Csrf,                          // true | false | auto
    pub multilang: bool, pub website: bool, pub sitemap: bool,
    pub cors: Option<&'static str>,
    pub save_session: Option<bool>, pub readonly: bool,
    pub routing: IndexMap<String, Value>,    // the remaining **kwargs of http.route
    pub handler: Handler,                    // the controller method
}
pub type Handler = Arc<dyn Fn(&mut Request, RouteArgs) -> BoxedHandler<'_> + Send + Sync>;
pub struct RouteArgs { pub path: Object, pub kwargs: Object }   // path arguments + query/form kwargs
```

A controller method is written with `http_route!`, the HTTP counterpart of the
ORM's `method!`:

```rust
http_route! {
    /// List databases.  (docstring)
    async fn list_databases(req: &mut Request, args: RouteArgs) -> OdooResult<Response> {
        ...
        Ok(req.make_response(&[...]).await?)
    }
}

impl AddonDef for Web {   // in the addon's `controllers` list
    Route { path: "/web/database/list", methods: &["POST"], type_: RouteType::JsonRpc, auth: Auth::None,
            csrf: Csrf::False, handler: web_list_databases, ..Route::DEFAULT }
}
```

`routing_map.rs` ports `_generate_routing_rules` and `_check_and_complete_route_definition`
on top of this: path converters (`<int:id>`, `<string:name>`, `<path:rest>`,
`<model:pattern>`, `<lang>`), conflict detection, and the rule table per routing map
(`nodb` routes and the routes of the installed modules of a database). Matching a
request yields the `Route` plus its `RouteArgs`, or "not found".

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

## 9. Server

`server.py` is a gevent base server (`HTTPSocket`); the Rust port listens with
`tokio::net::TcpListener` on `http_port` (and on `gevent_port` for websockets,
later) and serves the `Application` through `axum::serve`, behind
`tower_http` layers (compression, trace). The per-request steps of
`HTTPSocket.process_request` (logging via `server_log::http_log`, limits, the
`HTTPBodyReader` size limits) are ported where they apply; gevent-specific code
(coroutine pools, `gevent.spawn`) is Dropped and listed.

## 10. Units

1. `http-core` — `root`, `requestlib`, `response`, `stream`, `facade`.
2. `http-routing` — `routing_map`, `router`.
3. `http-dispatch` — `dispatcher`, `retrying`, `server_log`.
4. `http-session` — `session`, `geoip`.
5. `http-server` — `server` (and the `main` wiring of the binary, in `odoo-server`).

All depend on `orm-core` for `Environment`; `http-core` is built on by the others.

## 11. Deliberate differences

- No werkzeug: its request/response classes are the `http` crate's types plus our
  own `Request` / `Response`; the proxy classes of `_facade.py` have no purpose.
- No global mutable `request`: a task-local set by `with_request` at the door of
  the application.
- Controllers are data (`Route`) registered by `AddonDef::controllers`, not
  classes discovered by import.
- WSGI middleware (`SharedDataMiddleware`, `ProxyFix`, werkzeug `DebuggedApplication`)
  are Dropped; what they did (static files, proxy headers, the debugger) is either
  ported into `Application` or listed as missing.
