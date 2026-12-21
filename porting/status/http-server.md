# http-server
- Crate: odoo-http
- Source: odoo/http/server.py
- Status: complete (every symbol ported, dropped with a documented reason, or
  the single `todo!()` below; the h11/gevent machinery maps onto hyper per
  docs/HTTP_DESIGN.md §9)
- Verification: `u.cmd http-server check` — zero errors, zero warnings (dev
  and test profiles); `u.cmd http-server test` — 175 passed / 0 failed /
  1 ignored (the pre-existing router ignore of http-dispatch's set_csp todo),
  doctests clean. This unit's 9 tests (server.rs) are all green.

## Ported
- server.rs (single file, ~1050 lines):
  - the constants: `RECV_SIZE` (kept as documented, hyper sizes its own
    reads), `MAX_INCOMPLETE_EVENT_SIZE` (mapped onto the
    `http1::Builder::max_header_size` of the connection builder),
    `SERVER_SOFTWARE` / `SERVER_AGENT` (`odoo/{release::SERIES} hyper/1` —
    the Python joins `odoo/{series}`, `h11.PRODUCT_ID` and wsgiref's
    `sys_version`; the port names the Rust HTTP stack), and the
    `format_date_time(time.time())` stand-in
    (`odoo_tools::send_file::http_date_from_timestamp`).
  - `_verify_target` (on the parsed target string — hyper parses the target,
    absolute-form and non-origin-form rejected the same way),
    `_verify_headers` (Content-Length + Transfer-Encoding), the
    `RemoteProtocolError` struct standing for `h11.RemoteProtocolError` with
    its `error_status_hint`, and `protocol_error_response` (the h11.Response
    of the error path: date, server, connection close, content-length 0,
    no body).
  - `HTTPSocket` (`sock` / `addr` / the `prelude` argument of `__init__`;
    the h11 connection, `h11request` and `h11response` are hyper's),
    `process_request` — the connection is served by
    `http1::Builder::serve_connection` over the `SocketIo` adapter (the
    hyper-util `TokioIo` stand-in, with the prelude drained before the
    socket reads); a parse/user/timeout error of the connection logs the
    INFO line of the Python error path (hyper answered the 4xx itself), a
    closed/io/cancelled connection is the `except ConnectionError: return`
    branch (debug only).
  - `HTTPService` — the per-request body of `process_request`, shared by the
    connection path (hyper service on `http::Request<Incoming>`) and the
    axum fallback (`tower::Service` on `http::Request<axum Body>`,
    `Router::fallback_service`-compatible): `scope_thread_info` wrapping,
    `reset_thread_info()` first, the request checks, the `[REQ]` DEBUG log,
    the application call (`ApplicationService(router::root())` — the Python
    `root(wsgi_environ, self.start_response)`), `start_response`, and the
    final response log. `request_ip` is the `ip` attribute (client address
    until the X-Forwarded-For header — the ProxyFix step of `_make_environ`)
    and the peer address is handed to the application as the `ConnectInfo`
    request extension (the `REMOTE_ADDR` of the environ).
  - `start_response(status, response_headers)` — the mandatory-headers block
    verbatim: `Connection: close` appended when absent, the
    upgrade-without-Upgrade and invalid-Connection `ValueError` branches,
    `Server` and `Date` added when missing; then the `[RES]` DEBUG log and
    the body wrapped in `CountingStream`.
  - `CountingStream` (an `http_body::Body` over `BodyDataStream`, size hint
    preserved so buffered responses keep their Content-Length framing): the
    `bytes_sent` counter of `process_request`, the final
    `_log(INFO|ERROR, '', extra={http_response_body, http_headers: ()})` at
    the end of the body, and the same line from `Drop` (the
    `except ConnectionError` branch of the Python send loop).
  - `_log(level, msg, req, res, extra)` — the `http_log` wrapper with the
    `remote_addr` default (`kwargs.setdefault('extra',
    {}).setdefault('remote_addr', self.ip)`).
  - `serve(listener)` — the axum serving loop of the threaded mode
    (docs/HTTP_DESIGN.md §9): `axum::serve` over
    `Router::new().fallback_service(HTTPService)` with
    `into_make_service_with_connect_info::<SocketAddr>()`; the caller binds
    (the Python binds in odoo/service/server.py, not here).
  - Tests: `_verify_target` / `_verify_headers` (all the target and header
    shapes of the RFC9112 comments), `SERVER_SOFTWARE`/`SERVER_AGENT`,
    `protocol_error_response`, `start_response` (mandatory headers added and
    kept, the three Connection branches), `CountingStream` (byte counting +
    end logging, the error path), `request_ip` (peer address, the
    proxy-mode X-Forwarded-For rewrite with and without the header), and the
    `SocketIo` adapter over a loopback socket pair (prelude first, then the
    socket read, and a write reaching the client).

## Not ported (todo!() in code)
- `clear_routing_maps(db)` — the per-database routing-map invalidation
  signal (the ormcache clearing that reaches `ir.http.routing_map` when
  modules install/uninstall, router.py:407 area / registry cache signaling):
  the cache lives in router.rs's private `Application.db_routing_maps` and
  router.rs is not this unit's file. The integrator adds
  `Application::clear_routing_maps(db)` to router.rs, replaces the todo with
  the call, and wires the registry signaling to it (see For the integrator).

## Dropped (no Rust equivalent needed)
- `_make_environ` and the WSGI environ — no WSGI in the port. Consumers:
  `REQUEST_METHOD`/`PATH_INFO`/`QUERY_STRING` are the `http` crate parts;
  `REMOTE_ADDR` is the peer address (the `ConnectInfo` extension) with the
  proxy-mode rewrite; the `HTTP_*` header filtering (skip `_`, merge
  duplicates), `CONTENT_TYPE`/`CONTENT_LENGTH`, the `SERVER_*` /
  `wsgi.multithread`/`multiprocess`/`input_terminated` flags, the
  `socket`/`odoo.trailing_data` keys and the `SERVER_PORT`
  `gevent_port if odoo.evented` selection have no consumer (the port's
  `Request` reads the `http` types; `router::EVENTED` covers the evented
  global). The ProxyFix environ rewrite is inlined in `Application::serve`
  (unit http-routing) and mirrored here for the log ip (`request_ip`).
- `HTTPBodyReader` (`readable`/`read`/`readinto`) — the request body is
  hyper's `hyper::body::Incoming` (h11's incremental body events are
  hyper's); the size limits live in `Application::serve`'s buffering (the
  413) and http-core's form parsing; the `TimeoutError` → `RequestTimeout`
  and `RemoteProtocolError` → `werkzeug_exceptions[hint]` mappings are
  hyper's (408 on the header read timeout, 400 on parse errors). The
  `sock.recv(RECV_SIZE)` sizing is hyper's.
- `start_response`'s `InformationalResponse` branch
  (`status_code.is_informational`) — an axum handler cannot return an extra
  1xx response; hyper sends the informational responses itself.
- the `Expect: 100-continue` block of `process_request` (the `[100]` DEBUG
  log) — hyper answers the Expect header automatically when the body is
  polled; there is no hook for the log line.
- the `SWITCHED_PROTOCOL` branch (HTTP/1.1 101 websocket upgrade,
  `wsgi_response.close()`) — websockets are not served through this path yet
  (docs/HTTP_DESIGN.md §9: the `gevent_port` listener comes later); hyper's
  upgrade machinery (`serve_connection_with_upgrades`) is not used.
- the h11 assertions (`type(event) is h11.Request`,
  `our_state is h11.MUST_CLOSE`, `eof == b''`) — hyper internals.
- `import odoo` / `odoo.evented` — the evented global lives as
  `router::EVENTED` (unit http-routing); nothing in the ported file reads it
  (the only Python readers were the environ flags).

## Deviations from the Python behaviour
- **One request per connection**: enforced exactly like the Python
  (`start_response` adds `connection: close` when the application did not
  set a Connection header), but the mechanism is hyper closing the
  connection after the response instead of the raw socket.
- **The `ValueError` branches of `start_response`** (Connection: upgrade
  without Upgrade; an invalid Connection value): Python raises and the
  request dies with the caller's critical log (`http_client_thread`'s
  `except BaseException`); the port logs the message at ERROR and answers a
  bare 500 with the mandatory headers. The branch is dead in practice: the
  port's own `Response` objects are the only header sources.
- **`bytes_sent`**: Python counts the bytes handed to `sock.sendall` (stops
  at the send failure); the port counts the data frames the application
  produces. A client disconnect mid-body drops the stream, and the `Drop`
  guard logs the line with the count so far at INFO — the Python
  `ConnectionError` branch logs the same line at INFO (no exc_info); an
  application-body error logs the error at ERROR (the `exc_info` stand-in)
  before the INFO→ERROR line.
- **Framing of streamed bodies**: a response without an explicit
  Content-Length whose body is a stream is sent chunked (hyper's framing for
  an unknown size); werkzeug/h11 close-delimit it. Buffered responses keep
  the Content-Length framing (the counting body preserves the size hint).
- **The Date header position**: Python inserts the date at position 0; the
  port's HeaderMap has no positional insert (hyper's wire order is its own).
- **The protocol-error responses**: the Python `process_request` builds and
  sends the 4xx itself for the h11 errors it detects; in the port, the
  checks of `_verify_target`/`_verify_headers` build
  `protocol_error_response`, while the parse errors hyper detects itself are
  answered by hyper (400/408) and only logged here. The verify functions
  take the parsed target string instead of the raw bytes.
- **`SERVER_SOFTWARE`**: `odoo/{series} hyper/1` instead of the h11 product
  id and the Python `sys_version` (the concealment comment of the Python
  still applies: Odoo runs behind a proxy that replaces the header).
- **The `error_status_hint` of the timeout**: h11's RemoteProtocolError
  carried 408 for the socket timeouts; hyper's own header read timeout
  (default 30s, no timer configured — the socket timeouts of the workers,
  `ODOO_HTTP_SOCKET_TIMEOUT` / `settimeout`, belong to the callers, as in
  the Python service servers) answers its own 408.

## Dependencies added
- none: the file uses only the crates already listed in
  `crates/core/odoo-http/Cargo.toml` (axum, hyper, http, http-body-util,
  bytes, tokio, futures, tower, once_cell, log, odoo, odoo-tools). Note for
  the integrator: `hyper-util` is NOT a dependency (it is only transitive),
  hence the local `SocketIo` adapter standing for its `TokioIo`.

## For the integrator
- **The remote address gap** (the one thing this unit cannot finish alone):
  `Application::serve` (router.rs, unit http-routing) builds the port's
  `Request` with `remote_addr = None` outside proxy_mode — the WSGI environ
  had `REMOTE_ADDR` from the socket. This unit hands the peer address to the
  application as the `ConnectInfo<SocketAddr>` request extension on BOTH
  serving paths (`HTTPService::process_request` inserts it for the
  connection path; `into_make_service_with_connect_info` adds it for the
  axum::serve path). Make `Application::serve` read
  `parts.extensions.get::<ConnectInfo<SocketAddr>>()` as the fallback
  `remote_addr` (one line) so the geoip/device code and the log ident see
  the client address.
- **`clear_routing_maps`** (server.rs, the todo): add
  `Application::clear_routing_maps(db: &str)` (or `Option<&str>` for "all")
  to router.rs — clear `db_routing_maps` (and decide whether
  `nodb_routing_map` follows, server_wide_modules are static so probably
  not) — then replace the todo body with the call, and wire the registry
  cache signaling (units orm-*/service-*: `registry.signal_changes`,
  `setup_signaling`) to `odoo_http::server::clear_routing_maps`.
- **service-threaded** (server_threaded.rs:1000, server_threaded.rs:1498 —
  the `http_client_thread` / `http_client_greenlet` todos) and
  **service-workers** (server_workers.rs:532, `WorkerHTTP::process_request`):
  replace the todos with
  `tokio::spawn(HTTPSocket::new(client, addr).process_request())` (with
  `new_with_prelude(..., prelude)` where the caller carries one; the future
  is Send, spawnable). The socket settings of `WorkerHTTP::process_request`
  (settimeout/`ODOO_HTTP_SOCKET_TIMEOUT`, TCP_NODELAY, the FD_CLOEXEC drop)
  stay the service unit's business (socket2), like the Python.
- **service-server** (server.rs:637 of odoo-service, the threaded-mode
  branch of `start`, and the `router_root()` seam at :611): bind
  `http_interface:http_port` (or take the socket-activation listener) and
  call `odoo_http::server::serve(listener)`; the application handle is
  `odoo_http::router::root()` — the `App` placeholder type goes away. Who
  binds is the open question of service-server.md's For-the-integrator list;
  `serve` deliberately takes a bound listener so both choices work.
- **The server_log wiring of http-dispatch** (its status file lists this
  unit as the place): `scope_thread_info` + `reset_thread_info()` now wrap
  every request (server.rs, `HTTPService::process_request`); the
  `http_log` calls happen at the `[REQ]`, `[RES]`, protocol-error and final
  body line call sites of server.py. The remaining writers of the
  task-local are not this unit's: `add_query_time` (base crate Cursor,
  sql_db.py:435), `set_cursor_mode`/`set_req_ident` (router.py:421-434/542 —
  http-routing dropped them with the thread globals), `set_rpc_model_method`
  (service/model.py:104). They write the task-local this scope provides.
- **`Stream::new(type_: Url)`** (http-core's todo): its
  `router.root.get_static_file` dependency is answered by
  `crate::router::root().get_static_file(...)` (http-routing), not here.
- lib.rs of odoo-http already declares `pub mod server;` — nothing to change
  there for this unit.
- **Tests**: the end-to-end socket roundtrip through the real application is
  NOT written on purpose: every database-free request panics in
  `router::db_list` (`todo!`, unit modules-db) before the routing map, so a
  loopback roundtrip would abort the connection instead of answering. Write
  it once `db_list` lands (bind a `TcpListener` on 127.0.0.1:0, spawn
  `HTTPSocket::new(sock, addr).process_request()`, assert the 404 + the
  mandatory headers). The socket plumbing itself is covered by the
  `SocketIo` loopback test, and the per-request steps by their unit tests.
