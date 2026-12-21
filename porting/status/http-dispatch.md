# http-dispatch
- Crate: odoo-http (unit crate `porting/tmp/units/http-dispatch`)
- Source: odoo/http/dispatcher.py, odoo/http/retrying.py, odoo/http/server_log.py
- Status: complete (all three files ported; the gaps below are the explicit
  `todo!()`s and the documented deviations — no fabricated behaviour)

## Ported
- dispatcher.rs: the contract [`Dispatcher` trait + `BoxedDispatch`] kept
  verbatim (the default `pre_dispatch`/`post_dispatch` bodies of the Python
  base class are the trait's default method bodies, inherited by the three
  dispatchers like the Python inheritance), `serialize_exception`,
  `conceal_debug_traceback` (the `ContextDecorator` as a guard struct with
  `scope()` + `without_traceback_if_concealed`), the `_dispatchers` registry
  (`dispatchers()` + `dispatcher_for(RouteType)` over a static table of
  constructors), the default `pre_dispatch`
  (`session.can_save &= routing.get('save_session', True)`, the CORS headers,
  the OPTIONS preflight abort, `max_content_length`), the default
  `post_dispatch` (`save_session` + the `future_response.headers` merge +
  `root.set_csp`), `HttpDispatcher`, `JsonRPCDispatcher` (`jsonrequest`,
  `request_id`, `_response` with the JSON-RPC envelope and the
  `Date`/timestamp header, `handle_error` with the NotFound/SessionExpired
  codes) and `Json2Dispatcher` (the `jsonrequest | args` merge, the Response
  passthrough, the JSON error body). The shared tail of the three `dispatch`
  methods (Python `registry['ir.http']._dispatch(endpoint)`, ir_http.py:477:
  the captcha check through `env.model('ir.http')`, the handler call, the
  QWeb flatten) is inlined as `call_endpoint`; the werkzeug error page of
  `HTTPException.get_response` (exceptions.py `get_body`/`get_description`)
  is ported as `http_exception_response` for `HttpDispatcher.handle_error`.
  Tests: serialize_exception shapes, concealment, the registry,
  is_compatible_with, pre_dispatch (save_session + max_content_length),
  dispatch param merging + CSRF redirect without a database, handle_error
  pages/envelopes for the three dispatchers, `_response` envelopes (the
  `dispatch` doctest), the future_response headers merge.
- retrying.rs: `retrying(func, env, close_on_commit)` — the retry loop with
  `MAX_TRIES_ON_CONCURRENCY_FAILURE` (5), the exponential backoff
  (`random.uniform(0.0, 2 ** tryno)`, `time.sleep` → `tokio::time::sleep`),
  `cr.rollback()` between tries, the `ConcurrencyError` repr error string,
  the commit after the loop. The psycopg2 exception classes are mapped onto
  SQLSTATE classes (`is_integrity_error` = class 23, `is_operational_error`
  = classes 08/5x; `PG_CONCURRENCY_EXCEPTIONS_TO_RETRY` =
  `SqlError::is_concurrency_error`). Tests: success, propagation of
  non-caught errors, closed-cursor raise, the SQLSTATE class mapping (the
  full retry loop needs a live cursor — no database in this unit).
- server_log.rs: `reset_thread_info`, `run_in_isolated_context`,
  `http_log` (the `_HTTP_FORMAT` line, `_HTTP_EXTRA` defaults, the
  request/response line and header extraction, `_NO_BODY_STATUS`, the
  `Date` header → `30/Apr/2026 16:18:06` rewrite, the `pprint.pformat`
  headers line, the rounding, the `config.colors` substitutions and the
  uncolored/colored message pair), the Python thread attributes
  (`query_count`, `query_time`, `perf_t0`, `cursor_mode`,
  `rpc_model_method`, `req_ident`) as a task-local `THREAD_INFO` entered
  with `scope_thread_info()` and written through the accessors
  (`add_query_time`, `set_cursor_mode`, `set_rpc_model_method`,
  `set_req_ident`), and the color helpers `_colorize_ident`,
  `_colorize_request_line`, `_colorize_range` (+ the three
  `functools.partial` wrappers), `_colorize_body_length`,
  `_colorize_cursor_mode` with the exact ANSI byte sequences of
  `odoo::logging`'s patterns. Tests: the default line, the timings format
  (`str(round(x, 3))`), the request/response-driven line, the headers
  line, the no-body statuses, the `#rpc` request-line suffix, the ident
  forms, all five color functions, the task-local counters and the
  isolated-context accumulation.

## Not ported (todo!() in code)
- dispatcher.rs pre_dispatch (dispatcher.py:181) — the CORS
  `Access-Control-Allow-Origin` / `Access-Control-Allow-Methods` headers:
  `FutureResponse` has no header setter (`headers` is private in
  response.rs; the file belongs to unit http-core and is read-only in this
  unit). Needs a `FutureResponse::set_header` (or pub `headers_mut()`).
- dispatcher.rs pre_dispatch (dispatcher.py:187-191) — the CORS preflight:
  the `Access-Control-Max-Age` / `Access-Control-Allow-Headers` headers
  (same gap) then `abort(Response(status=204))` — the port has no
  abort-with-Response channel (serve_nodb/serve_db catch the
  `HTTPException` with `code is None`; needs a dedicated error variant or
  a pre_dispatch result change, docs decision).
- dispatcher.rs pre_dispatch (dispatcher.py:195) — callable
  `max_content_length`: the port's `Route` contract has no callable for it
  (`Readonly::Dynamic` exists only for readonly); non-callable values are
  ported.
- dispatcher.rs post_dispatch (dispatcher.py:216) — `root.set_csp`:
  router.rs is unit http-routing (not compiled in this unit). The two
  steps before it (`save_session`, the headers merge) run; the todo is the
  tail and the integrator replaces it with the `set_csp` call + the
  response return.
- dispatcher.rs dispatch (dispatcher.py:261, HttpDispatcher) —
  `raise BadRequest("Session expired (invalid CSRF token)")`: `OdooError`
  has no HTTP-400 variant (same gap as facade.abort, http-core). The CSRF
  failure logging is ported and runs before the todo.
- dispatcher.rs dispatch (dispatcher.py:363) — `abort(Response("Invalid
  JSON data", status=400))` (JsonRPCDispatcher): no abort-with-Response
  channel. The JSON parse itself is ported (`get_json_data`).
- dispatcher.rs dispatch (dispatcher.py:366) — `abort(Response("Invalid
  JSON-RPC data", status=400))` (non-object JSON-RPC payload): same gap.
- dispatcher.rs dispatch (dispatcher.py:436, Json2Dispatcher) —
  `raise BadRequest("could not parse the body as json: ...")`: no HTTP-400
  variant.
- dispatcher.rs call_endpoint (ir_http.py:485, inlined `ir.http
  ._dispatch`) — `result.flatten()` for QWeb responses: `Response::flatten`
  is not `Send` (it holds `&Response` across the render await;
  `Response` is `!Sync` because of the streamed bodies), so it cannot be
  awaited inside the Send-boxed dispatch futures. Needs flatten/render to
  be made Send (or `Response: Sync`) in http-core.
- retrying.rs (retrying.py:73) — `router._set_session_and_dbname(request)`
  after a rollback: unit http-routing. The files-rewind branch that
  follows (retrying.py:75-81) is dropped: the port's uploaded files are
  `{filename, content_type, data}` objects with the bytes already in
  memory, there is nothing to rewind.
- retrying.rs (retrying.py:88) — the IntegrityError message:
  `env._("The operation cannot be completed: %s", model
  ._sql_error_to_message(exc))` — `Environment::translate` is a todo in
  odoo-orm (unit tools-*) and `_sql_error_to_message` belongs to
  models_schema (unit orm-schema); the model lookup by
  `SqlError::table_name` is doable once those land. The branch raises the
  `todo!` before `ValidationError`.

## Dropped (no Rust equivalent needed)
- dispatcher.py `Dispatcher.__init__(request)` / the `request` property
  (weakref cycle breaking): the port passes `&Request` to every step
  (docs/HTTP_DESIGN.md §10), `dispatcher_for` builds stateless
  constructors.
- dispatcher.py `mimetypes` as a class attribute of mixed case — the port
  compares lowercase constants only (requestlib lowercases `mimetype`;
  see http-core's status file).
- retrying.py `env.cr._closing = close_on_commit` — the port's `Cursor`
  has no public `_closing` flag; with `close_on_commit=false` the cursor
  stays usable after the commit instead of refusing later uses.
- retrying.py the file-rewind branch (see above).
- server_log.py `http_log`'s `*args` — the port takes the message
  preformatted.
- server_log.py `contextvars.Context().run` — the isolated run shares the
  task (and its task-locals); the counter isolation is what the callers
  need (see Deviations).

## Deviations from the Python behaviour
- **`serialize_exception`'s `debug` field.** Python embeds the full
  traceback (`''.join(traceback.format_exception(exc))`); the port has no
  Python traceback, so `debug` always holds the exception-only line
  (`"{Type}: {message}\n"`) — exactly what Python produces for a
  *concealed* exception (`with_traceback(None)`, the shape
  test_http/tests/test_misc.py asserts for the concealed case). The
  concealment therefore only matters for the built-in flag (`AccessDenied`
  carries `conceal_debug_traceback = True`); `without_traceback_if_concealed`
  returns the error unchanged (nothing to strip).
- **`conceal_debug_traceback` cannot mark the error.** Python's
  `__exit__` sets `exc_value.conceal_debug_traceback = True` on the
  exception object as it propagates; the port's `OdooError` is a plain
  enum without such an attribute, so `ConcealDebugTraceback::scope` runs
  the body and lets the error through, logging the missed concealment at
  DEBUG. Giving `OdooError` a conceal flag (or a wrapper error) is an
  integrator decision.
- **`serialize_exception` names.** `name` = `{module}.{class}`; the module
  varies with the error family like Python's `__module__` would:
  `odoo.exceptions.*` for the exceptions.py family, `psycopg2.errors.*`
  (the SQLSTATE name in PascalCase, e.g. `UniqueViolation`) for SQL
  errors, `builtins.*` for CacheMiss (KeyError) and Internal
  (RuntimeError). Python's werkzeug HTTPExceptions would be
  `werkzeug.exceptions.*`; the port's abort-mapped errors carry the
  odoo.exceptions module of their variant.
- **SessionExpiredException / CheckIdentityException.** Recognized through
  `session::is_session_expired` (session.rs maps the exceptions onto
  `OdooError::AccessError` with two specific messages). `HttpDispatcher
  .handle_error` ports the full branch (`logout(keep_db=True)`, the
  `/web/login?redirect=...` redirect, the session rotation + `session_id`
  cookie when the user was connected, the mutated session written back with
  `set_session`); the `CheckIdentityException` sub-branch
  (`/web/session/identity` redirect) is NOT distinguishable yet (session.rs
  says the same) and falls through to the plain branch.
  `JsonRPCDispatcher.handle_error` sets `code=100` /
  `"Odoo Session Expired"` for them; `Json2Dispatcher.handle_error` treats
  them like the UserError branch (status 403).
- **`http_log`'s request line version.** h11's `http_version` is the bare
  `1.1` (the Python formats `HTTP/%(version)s`); the port renders the
  `http` crate's `Version` Debug (`HTTP/1.1`) without the extra prefix.
- **`http_log`'s headers with a response.** Python assigns
  `extra['http_headers'] = req.headers` then `= res.headers`: the response
  headers win when both objects are given (same in the port).
- **HttpDispatcher.handle_error's HTTPException rendering.** Python
  returns the exception object; the port renders werkzeug's default error
  page (`get_body`/`get_description`, ported as `http_exception_response`)
  for the error's status — user errors get `werkzeug_default_exceptions[
  http_status](args[0])` like the Python. The `except (KeyError,
  AttributeError)` fallback (`UnprocessableEntity`) is dead: the port's
  `http_status()` is always a known code. Non-user errors render as the
  Python `return InternalServerError()` (500, no description).
- **JsonRPCDispatcher dispatch result.** Python's `result = endpoint(**params)`
  is the raw endpoint return value; the port's `Handler` contract returns a
  `Response` for every route type, so a json route serializes its return
  value through `make_json_response` and the dispatcher reads the value
  back from the buffered body (`response_result_value`). The
  http_route! macro and the dispatcher must agree on this shape (see For
  the integrator). Json2's `isinstance(result, Response): return result`
  branch is the port's normal path; its `make_json_response(result)` tail
  belongs to the route macro.
- **JsonRPCDispatcher.handle_error's HTTPException branch** (`error['code']
  = 0` vs `404` vs `100`): the port's `OdooError` has no werkzeug
  HTTPException variants distinct from the user-error family — the
  `NotFound` branch maps onto `MissingError` (404) ✓, everything else
  takes code 0 (the werkzeug-only statuses appear as todos above).
- **Json2Dispatcher.handle_error's HTTPException branch**
  (`message=exc.description, arguments=(exc.description, exc.code)`, the
  headers minus Content-Type): not expressible — the port's non-user
  errors all take the Python `else` branch (status 500, plain
  serialize_exception). `exc.response` (set by serve_nodb for the nodb
  404 page) has no carrier on `OdooError`.
- **pre_dispatch / post_dispatch are trait default bodies** instead of an
  ABC base class; `post_dispatch` runs `save_session` + the headers merge
  and todos on `set_csp` (see Not ported).
- **server_log's thread attributes are a task-local**
  (`THREAD_INFO` + `scope_thread_info`): entered by the server around a
  request, skipped silently outside (the `hasattr(current_thread,
  'query_count')` semantics of sql_db.py:435). `run_in_isolated_context`
  shares the task instead of running in a fresh `contextvars.Context()`.
- **`http_log` cannot attach `colored_message`.** The port's `log` record
  has no extras (`LogRecord` maps `colored_message` onto `record.message`),
  so the colored variant is computed (and unit-tested) but dropped; the
  uncolored message is emitted, like Python's `_logger.log(level,
  uncolored_message)`.
- **`http_log`'s `%(http_headers)s` is always the pformat shape** when
  rendered (Python assigns `pprint.pformat(...)` under the same condition
  that selects `_HTTP_FORMAT_HEADERS`, so the raw list %-format never
  reaches an output line). The port renders pairs as `('name', 'value')`
  strings — the h11 headers are bytes in Python (`b'name'`).
- **`_colorize_ident`'s big-endian modulo** is folded over the bytes
  (`acc = acc*256 + byte % 11`), equal to Python's
  `int.from_bytes(ident.encode()) % len(PID_COLORS)` (arbitrary
  precision).
- **`_colorize_request_line` on an unparseable status** falls back on 500
  where Python's `HTTPStatus(status)` would raise ValueError (the caller
  guards `-`, so only a malformed status string could reach it; a log
  function must not crash the server).
- **`http_log` without a response `Date` header** keeps the fallback date
  where Python would raise AttributeError (`headers_get(b'date').decode()`).
- **The `odoo.http.server.headers` logger level** comes from the log
  configuration (`odoo.http.server.headers:WARNING` in the default log
  config) instead of the Python `_logger_headers.setLevel(logging.WARNING)`.

## Dependencies added
- none: `rand` was already appended to `crates/core/odoo-http/Cargo.toml`
  by unit http-session (`random.uniform` of retrying.py needs it too) and
  the scratch manifest carries it since the coordinator's regeneration.

## For the integrator
- The contract trait at the top of dispatcher.rs is untouched (same
  signatures); the default bodies were added to `pre_dispatch`/`post_dispatch`
  (the Python base-class logic) — implementers may override them.
- The unit scratch harness needed two manual fixes while the generator
  caught up (both are now in the regenerated crate, keep them when
  regenerating): `#[path ... session/mod.rs] pub mod session;` +
  `#[path ... geoip.rs] pub mod geoip;` in
  `porting/tmp/units/http-dispatch/src/lib.rs` (session/mod.rs imports
  `crate::geoip::GeoIP`; the generator includes session but not geoip).
- `FutureResponse::set_header` (or pub `headers_mut()`) in response.rs
  replaces the two CORS-header todos of `pre_dispatch` (dispatcher.py:181,
  188).
- An abort-with-Response channel (an `OdooError` variant carrying a
  `Response`, caught by serve_nodb/serve_db like the Python
  `HTTPException` with `code is None`) replaces the dispatcher.py:187
  (204 preflight), dispatcher.py:363 and dispatcher.py:366 todos, and the
  CSRF `BadRequest` (dispatcher.py:261) + Json2 parse error
  (dispatcher.py:436) if a 400 variant comes with it.
- `router.rs::root.set_csp(response)` (unit http-routing) replaces the
  post_dispatch todo, followed by returning the response; the merge helper
  `extend_future_response_headers(&mut response, req)` is already in place
  and must stay between `save_session` and `set_csp`.
- `router.rs::_set_session_and_dbname(request)` (unit http-routing)
  replaces the retrying.py:73 todo; retrying.py:75-81 (files rewind) is
  dropped with the FileStorage objects.
- The IntegrityError branch of retrying (retrying.py:82-91): wire
  `Environment::translate` (odoo-orm) and `Records::call("_sql_error_to_message")`
  (orm-schema) — the model lookup by table name goes through
  `env.registry()` / `ModelClass::table()`.
- The json-route result convention: the http_route! macro serializes
  json/json2 route return values through `make_json_response` (the
  dispatcher reads them back — `response_result_value`) for jsonrpc, and
  Json2 passes the handler's Response through. If the macro instead hands
  raw values, the two dispatchers need the value channel redesigned.
- `_set_request_dispatcher` wiring (router.py:545): `dispatcher_for(
  route.type_)` builds the per-request dispatcher; `JsonRPCDispatcher::new()`
  / `Json2Dispatcher::new()` start with an empty payload, `dispatch`
  fills them (the Python `__init__` state).
- server.rs (unit http-server): wrap request handling with
  `server_log::scope_thread_info(...)` before the first
  `reset_thread_info()`, call `server_log::add_query_time(delay)` from the
  cursor after each query (sql_db.py:435 — the base crate's Cursor needs
  the hook), `set_cursor_mode`/`set_req_ident` from router.py:421-434/542,
  `set_rpc_model_method` from service/model.py:104, and call
  `http_log(level, msg, req_parts, res_parts, &extra)` where the Python
  passes h11 objects (the port takes `http::request::Parts` /
  `http::response::Parts` and an overrides `Object`).
- Give `OdooError` a conceal-debug-traceback flag (or a wrapper) to make
  `ConcealDebugTraceback::scope` actually mark errors; until then only the
  built-in AccessDenied concealment applies.
- Verification state: `u.cmd http-dispatch check` passes with zero errors
  and zero warnings in this unit's files. The unit test run (cargo test on
  `porting/tmp/units/http-dispatch`, i.e. `u.cmd http-dispatch test`) is
  fully green: lib tests 151 passed / 0 failed (including routing_map's,
  once unit http-routing landed), doctests clean (the Python `.. code-block`
  of the conceal_debug_traceback docstring is fenced as ```text```, rustdoc
  would otherwise compile it as a Rust doctest). All 37 tests of this unit
  pass (dispatcher 18, retrying 4, server_log 15). The integration notes of
  http-session (session/mod.rs, store.rs) were consumed: the dispatcher
  wires `save_session`, `logout`, `session_store().rotate`,
  `get_session_max_inactivity` and `is_session_expired` directly; the
  SessionExpiredException branches of dispatcher.py:280-301 and :394 are
  ported through them.
