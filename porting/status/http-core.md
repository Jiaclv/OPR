# http-core
- Crate: odoo-http (unit crate `porting/tmp/units/http-core`)
- Source: odoo/http/__init__.py, odoo/http/requestlib.py,
  odoo/http/response.py, odoo/http/stream.py, odoo/http/_facade.py
- Status: partial (all five files ported; the remaining gaps are the
  `todo!()`s listed below — QWeb rendering, one session-module helper, one
  routing-module hook and unrepresentable abort statuses)

## Ported
- root.rs: the `odoo.http` namespace of `__init__.py` — the task-local
  `request` (`REQUEST_VAR` over `tokio::task_local!`, set by `with_request`
  at the door of the application, docs/HTTP_DESIGN.md §2), `request()`
  (panics outside a request like the unbound LocalProxy), `request_opt()`,
  and the package re-exports (`Request`, `HttpRequest`, `Response`,
  `FutureResponse`, `EndpointResult`, `Session`, `Stream`,
  `borrow_request`, `fragment_to_query_string`, `is_cors_preflight`).
- requestlib.rs: `Request` (`#[derive(Clone)] Arc<RequestInner>` with
  interior mutability; fields httprequest/db/registry/env/session/
  session_id/dispatcher/endpoint (`MatchedRoute` = route + args)/params/
  future_response + the cached properties), `new`, `update_env`,
  `update_context`, `context`, `uid`, `cr`, `bearer_readonly`,
  `best_lang` (cached), `cookies` (cached), `csrf_token`,
  `validate_csrf`, `default_context` (todo), `default_lang`,
  `get_http_params` (query string + urlencoded form + multipart files,
  first-value-wins like a MultiDict), `get_json_data`, `make_response`,
  `make_json_response`, `not_found`, `redirect` (with the werkzeug
  redirect page and the `local` sanitization), `redirect_query`, `render`,
  `reroute`; the free functions `borrow_request`, `fragment_to_query_string`
  (wraps a `Handler`), `is_cors_preflight`; `CSRF_TOKEN_SALT`; the raw
  `HttpRequest` (http crate parts + buffered body + the `_facade.py` size
  limits) with method/path/query_string/full_path/headers/mimetype/
  content_length/remote_addr accessors and `send_file_request()`; the
  werkzeug/babel helpers the file leans on:
  `parse_accept_language_best` (RFC 9110 q validation, specificity+quality
  sort, `Accept.best` semantics), `parse_locale` + `LOCALE_ALIASES`
  (babel 2.19, fetched and checked against the wheel), `parse_cookie_header`
  (werkzeug's cookie regex as a hand parser, quoted values unquoted),
  `url_encode`, and the Python-shaped `json_dumps`
  (`ensure_ascii=False`, separators `, `/`: `, `default=json_default via
  `Value::to_json` — odoo-tools only exposes the scriptsafe variant).
- response.rs: `Response` (status + ordered HeaderMap + body
  (`ResponseBody::Empty/Bytes/Stream`) + template/qcontext/uid), `new`/
  `with` (default `text/html; charset=utf-8`), `load` (from
  `EndpointResult`: Response/Error/Bytes/Text/None with the
  HTTPException warning), `set_default`, `is_qweb`, `render` (todo),
  `flatten`, `set_cookie` (async — the `ir.http._is_allowed_cookie`
  check; `CookieExpiration` maps Python's `-1`/`None`/datetime),
  `IntoResponse` for axum; `FutureResponse` (the headers placeholder with
  the same `set_cookie`); `dump_cookie` — werkzeug's Set-Cookie
  serialization ported faithfully (path quoting, value quoting with the
  RFC 6266 escape set + 3-digit octal escapes, attribute order
  Domain/Expires/Max-Age/Secure/HttpOnly/Path/SameSite, SameSite
  validation, sync_expires, the 4093 max-size warning).
- stream.rs: `content_disposition` (RFC 6266 filename*, url_quote with
  safe=''), `STATIC_CACHE`/`STATIC_CACHE_LONG`, `Stream`
  (`StreamType::Data/Path/Url`, `StreamEtag::Auto/Value`, the class
  attributes as fields with Python's defaults), `new` (the constructor
  asserts), `from_path` (file_path + adler32 of the path + stat metadata
  + guess_type + the `{mtime}-{size}-{check}` etag), `read`,
  `get_response` (URL redirect 301/302 + Cache-Control; else
  `odoo_tools::send_file` for the whole conditional machinery — 200/206/
  304/412/416, ETag/Last-Modified/Range — with the file slice streamed
  through `tokio_util::io::ReaderStream` after a seek, the X-Sendfile →
  X-Accel-Redirect + `Content-Length: 0` swap inside the filestore,
  `X-Content-Type-Options: nosniff`, the CSP header, and the
  public/private/immutable Cache-Control adjustments); cache-control
  parse/render helpers standing in for werkzeug's `ResponseCacheControl`.
- facade.rs: `DEFAULT_MAX_CONTENT_LENGTH` (128MiB), `MAX_FORM_SIZE`
  (10MiB), `abort` (mapped onto the port's error taxonomy for 403/404/
  409/422, the werkzeug descriptions).

## Not ported (todo!() in code)
- requestlib.py:287 `Request.default_context` — needs
  `session.get_default_session()` (unit http-session; the function does
  more than its dict literal suggests: `secrets.token_urlsafe`,
  `create_time`).
- response.py:92 `Response.render` (and the `lazy=False` branch of
  `Request.render` through it) — `ir.ui.view._render_template` until the
  ir.qweb engine exists.
- stream.py:94 `Stream::new` for `type_='url'` — `router.root.get_static_file`
  (unit http-routing; the 301/302 redirect branch of `get_response` is
  ported and tested by constructing the fields directly).
- _facade.py:286 `abort(status)` for any status the error taxonomy cannot
  represent (everything but 403/404/409/422 — `OdooError` has no generic
  HTTPException variant; mapping one would invent behaviour).

## Dropped (no Rust equivalent needed)
- _facade.py proxy classes: `Authorization` (→ `http` header parsing +
  `odoo_tools::api_key`), `Headers` (→ `http::HeaderMap`),
  `ResponseCacheControl` (→ the cache-control helpers of stream.rs),
  `ResponseStream` (→ `axum::body::Body` streaming), `SafeResponse`
  (→ our `Response`), `HTTPRequest` (→ our `HttpRequest` + `Request`).
  The werkzeug monkey-patches (`HTTPException.get_response`,
  `werkzeug.exceptions.abort = abort`) go with them.
- `__init__.py`: `import odoo.init` (the base crate has `odoo::init`; no
  import side effects), the re-exports of `Controller`/`route` and of the
  sub-modules `dispatcher`/`geoip`/`retrying`/`router`/`server`/`session`/
  `stream` (other units; see For the integrator).
- `root_path`: no such symbol exists in `odoo/http/__init__.py` of 20.0
  (the design doc's module table mentions it); `router.py`'s global `root`
  is unit http-routing.
- requestlib.py: `threading.current_thread().uid/.url` in `update_env` /
  `reroute` and `_cr = cr` (a WSGI-thread alias) — no thread globals in
  the async port; the PEP 3333 latin-1 encoding dance of `reroute`
  (unicode paths end to end); `typing.TYPE_CHECKING` blocks.
- response.py: `FutureResponse.charset` / `max_cookie_size` class
  attributes (werkzeug internals), the `UnsafeResponse`/`SafeResponse`
  swap at the bottom of the file.
- stream.py: the `**send_file_kwargs` escape hatch of `get_response`
  (the odoo-tools `send_file` signature is fixed); `Stream` instances
  constructed by bare struct literal bypass `new()`'s validation, like
  the Python `__dict__.update(kwargs)` bypassed `__init__`.

## Deviations from the Python behaviour
- The Python request starts with no `session` / `session_id` /
  `dispatcher` attributes at all (set later by the router); the port
  starts with an empty `Session`, `session_id = ""` and no dispatcher —
  `env()`, `dispatcher()` and `db()` return errors instead of `None`
  attributes until the router fills them (`set_env`, `set_dispatcher`,
  `set_db`, `set_session`, `set_session_id`, `set_registry`,
  `set_endpoint`, `set_params`).
- The global `request` is a task-local (docs/HTTP_DESIGN.md §2);
  `borrow_request` cannot *unexpose* a task-local inside its own scope,
  so it returns the request and leaves it exposed, keeping the Python
  deprecation warning. `Request.update_env` does not re-point
  `transaction.default_env` (odoo-orm exposes no public setter).
- `cookies` skips the `registry['ir.http']._sanitize_cookies` hook: it is
  a no-op in base 20.0 (ir_http.py:428, no addon overrides it) and a
  model call would need the registry; first value wins per key
  (MultiDict.get semantics).
- Uploaded files (`httprequest.files`) are `Value::Object`s with the keys
  `filename` / `content_type` / `data` (binary) instead of `FileStorage`
  objects — the port has no file-like class.
- `mimetype` lowercases the content type (werkzeug does not); the
  dispatchers' `in cls.mimetypes` checks only compare lowercase
  constants, so this can only widen the match.
- Form parsing happens for POST/PUT/PATCH/DELETE only (werkzeug's
  `_supported_methods`); the multipart parser is axum's (multer) behind a
  synthesized request with `DefaultBodyLimit::max(usize::MAX)`.
- `make_json_response` sets `Content-Length` to the BYTE length of the
  serialized JSON (Python sets the character count of the `str`; the
  port's value is the one that goes on the wire). The serialization keeps
  Python's separators and `ensure_ascii=False` (a local formatter; the
  dates/binary conversions come from `Value::to_json`, the recursive
  equivalent of `default=json_default`).
- `redirect` with a database inlines base 20.0's
  `ir.http._redirect` (ir_http.py:509), which is exactly
  `werkzeug.utils.redirect(location, code, Response=Response)`; an addon
  override of `_redirect` is not reached (the ORM calling convention
  cannot return a `Response`) — see For the integrator.
- `csrf_token`/`validate_csrf` keep the exact HMAC-SHA1 scheme; the
  pure core (`csrf_token_message`, `csrf_token_hmac`,
  `csrf_token_is_valid`) is factored out for database-less tests. The
  `STORED_SESSION_BYTES` (42) and `DEFAULT_LANG` ("en_US") constants of
  session.py are mirrored locally (they are needed before unit
  http-session lands); `best_lang` reproduces babel's `parse_locale`
  shape validation but cannot check the locale exists in CLDR data (an
  unknown shape-valid locale is accepted where babel would raise
  ValueError).
- `not_found` returns the `OdooError::MissingError` variant (HTTP 404)
  where Python returns a werkzeug `NotFound` exception object; the
  dispatcher's `handle_error` renders it.
- `Stream.last_modified` is a `NaiveDateTime` (the shape odoo-tools'
  `send_file` consumes) where Python keeps the raw `st_mtime` float.
- `Stream::get_response` takes `req: &Request` explicitly instead of
  reading the global `request` (the port's idiom); `Request::render`'s
  `**kw` forwarding to the response constructor has no equivalent.
- `dump_cookie` (response.rs) does not port the IDNA encoding of the
  domain (ASCII domains pass through, port and leading dots stripped) or
  the `partitioned` parameter (never used by odoo.http).

## Dependencies added
- `sha1 = { workspace = true }` in `crates/core/odoo-http/Cargo.toml`
  (AGENTS.md rule 2): the CSRF tokens are HMAC-SHA1 (requestlib.py:255)
  and sha1 was in `[workspace.dependencies]` without being listed by this
  crate. Nothing else added; the unit scratch manifest's missing
  `odoo-orm` dependency was a generator bug, fixed by the coordinator's
  regeneration (the scratch manifest now carries
  `odoo-orm = { path = "deps/odoo-orm" }` and `sha1 = "0.10"` itself).

## For the integrator
- root.rs re-exports only what this unit owns; `lib.rs` should add the
  `pub use crate::routing_map::{Controller, route};` and the sub-module
  re-exports of `__init__.py` once units http-routing / http-dispatch /
  http-session / http-server land.
- Replace the `todo!()`s: `Request.default_context` ←
  `crate::session::get_default_session()` (http-session);
  `Response::render` / the eager `Request::render` branch ← the ir.qweb
  engine; `Stream::new(type_: Url)` ← `crate::router::root.get_static_file`
  (http-routing); `facade::abort` for other statuses needs a generic
  HTTP-error variant in `OdooError` (docs decision first).
- router.py wiring on this Request API: `_set_session_and_dbname` →
  `set_session` + `set_session_id` + `set_db`; `serve_db` →
  `set_registry` + `set_env` (Environment::new(cr, session.uid,
  session.context, false, registry)); `_set_request_dispatcher` →
  `set_dispatcher(Arc<dyn Dispatcher>)`; `_match` result →
  `set_endpoint(MatchedRoute { route, args })`; the dispatchers set
  `params` via `set_params` and lower the limit via
  `set_max_content_length`; `with_request` wraps the whole application
  call tree.
- The dispatchers read `params` from `Request::params()` and
  `is_cors_preflight` / `fragment_to_query_string` from here;
  `Request::cookies()` returns first-value-per-key (session.py's
  `save_session` does `request.cookies.get('session_id')`).
- `Request::redirect` inlines base's `_redirect`; if an addon overrides
  `ir.http._redirect`, the hook must be re-wired (a model method cannot
  return a `Response` through `Records::call` — same shape problem as
  the `_serve_ir_http_fallback` of docs/HTTP_DESIGN.md §4).
- `Response::set_cookie` / `FutureResponse::set_cookie` are async and
  read `crate::root::request_opt()` to run the `ir.http
  ._is_allowed_cookie` check — needs the `base` addon at run time.
- odoo-orm: give `Transaction` a public `set_default_env` (or have
  `Environment::derived` do it) so `Request::update_env` can re-point
  `transaction.default_env` like the Python does.
- Test files of stream.rs are written into the unit crate's `target/`
  dir (file_path only accepts paths under the addons paths / root path).
