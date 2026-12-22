# tests-http
- Crate: odoo-tests (`crates/core/odoo-tests`)
- Source: `odoo/tests/common.py` L373-562 (`BlockedRequest`, `MockHTTPClient`) and
  L1533-3073 (`ChromeBrowserException`, `run`, `save_test_file`, `ChromeBrowser`,
  `NoScreencast`, `Screencaster`, `_find_executable`, `Opener`, `Response`,
  `Transport`, `JsonRpcException`, `HttpCase`)
- Status: complete (the cross-unit / missing-library seams are `todo!()` — see
  "Not ported"; verified: `u.cmd tests-http check` clean, `u.cmd tests-http test`
  186 passed / 0 failed / 1 ignored, 0 warnings; the ignored test is
  tests-common's PostgreSQL one)

## Ported
- `common_http.rs`: the entry module — the `#[path]` submodule split and the
  re-exports, mirroring `common.rs`.
- `common_http/url_utils.rs`: the `urllib.parse` pieces common.py imports —
  `urlsplit` / `urlunsplit` (`SplitResult`, compared field by field like the
  Python namedtuple), `urljoin` (base-scheme defaulting, netloc/path/relative
  merge with `.`/`..` resolution), `parse_qsl` (keep_blank_values=False) and
  `urlencode` (quote_plus) — hand-ported over strings (no `url` dependency in
  the unit crate; nothing is normalized, like urllib).
- `common_http/encoding.rs`: the `binascii`/`base64`/`uuid` stand-ins —
  `a2b_base64` (lenient decode, alphabet chars only), `b64encode`,
  `uuid4_str` (version-4 shape; entropy from clock+pid+counter, see the
  integrator note) — with round-trip and shape tests.
- `common_http/mock_client.rs` (L373-562): `BlockedRequest`,
  `PreparedRequest` (+ `request._cookies`), `MockResponse` (ok/text/json/
  header), the urllib3-flavoured `parse_url` (scheme/host/port/path/query,
  userinfo and IPv6 shapes), `MockHTTPClient` (`new` with the two Python
  validations, `_request_matches` exactly as the Python, `enter`/`exit` +
  `MockGuard` instead of the `with`/`patch.object` pair, `py_repr` with the
  `str(...)!r` quirks, `assert_called`/`assert_called_once`/
  `assert_not_called` with the Python messages), the free
  [`mock_client::send`] walk over the global `MOCK_STACK` (innermost mock
  first, delegating to the previously active send — the patched
  `Session.send`).
- `common_http/chrome.rs` (L1533-2393): `ChromeBrowserException`, `run` (a
  spawned-task wrapper, see Deviations), `save_test_file` (the three
  fullmatch asserts, the strftime `%f`→`%6f` translation, the
  `screenshots/<db>/<directory>` tree, the runbot-level log),
  `remote_debugging_port` (the class attribute in an atomic),
  `SettableFuture` (a `concurrent.futures.Future` port: set_result/
  set_exception/cancel/done/cancelled/result(timeout)/exception/wait_all with
  the InvalidState/Cancelled/Timeout semantics), the `WsSocket`/`WsError`
  traits standing for `websocket-client`, `BrowserError`
  (Cancelled/Timeout/Browser), `ExitStack` (LIFO cleanups),
  `ChromeBrowser` (`new` — the full setup order: user-data temp dir, the
  chrome-log cleanup, `_chrome_start`, `_open_websocket`, screencaster
  creation, the receiver task, Runtime/Page/Fetch/Emulation enables and the
  device-metrics override, the `_ws_winddown` registration;
  `ws_winddown`, `throttle`, `stop`, `executable`, `_spawn_chrome` (the
  DevToolsActivePort polling loop, the warnings, the SkipTest),
  `_chrome_start` (+ `chrome_switches` as a pure, tested function and
  `terminate_chrome` for the finally), `read_log`, `_json_command` (the
  retry/backoff loop with reqwest), `_receive`/`_receive_events` (the full
  JSON-RPC dispatch with the connection-lost handling),
  `process_message`/`handle_event` (the `_handlers` table),
  `_websocket_request`/`_websocket_send` (single id per send, futures in
  `_responses`), `_handle_request_paused` (Fetch.continueRequest vs
  fetch_proxy), `_handle_console` (the %s/%d/%c formatting via
  `console_formatter` + `_from_remoteobject`, the stack, the IGNORED_MSGS
  redirect, the error_checker/had_failure flow, the `@run _get_heap` and
  `@run _check_form` tasks), `_handle_exception`, `_handle_frame_stopped_loading`,
  `take_screenshot` (the add-done-callback task), `set_cookie`/
  `delete_cookie`, `_wait_ready`, `_wait_code_ok`, `navigate_to`,
  `_from_remoteobject`, `_format_stack` (LINE_PATTERN), `console_formatter`,
  `to_level` (the `_TO_LEVEL` map), plus a `#[cfg(test)] for_test`
  constructor driving the handlers against a mock socket.
- `common_http/screencast.rs` (L2395-2498): the `Screencast` trait (the
  browser is a method argument, not a stored back-reference),
  `NoScreencast`, `Screencaster` (`new` with the `frames-<ts>` directory,
  `start`, `__call__` (ack + `frame_NNNNN.png` writes), `__exit__` (stop +
  rmtree), `save` (the 5s wait, the concat script with the timestamp
  durations and the trailing `file` line, the ffmpeg lookup via
  `find_in_path`, the encode subprocess, the success/failure logs)), plus
  the `RecordingSocket` test helper (a `WsSocket` implementation).
- `common_http/executable.rs` (L2502-2534): `_find_executable` — the
  `ODOO_BROWSER_BIN` check, the linux/Darwin/Windows searches (`find_in_path`
  for linux, `expandvars` for the `%ProgramFiles%` forms), the
  `functools.cache` static, the `SkipTest("Chrome executable not found")`.
- `common_http/opener.rs` (L2537-2619): `Cookie`, `Opener` (the session
  state — cookie jar with domain matching, default headers — over shared
  reqwest clients; `cookies_set/get/pop`; `real_send` = the
  `super().request` — query params, header/cookie merge, json/multipart/
  data body encoding, `wire_send` as the real client), `OpenerRequest` (the
  keyword arguments of `url_open`), `Response` (`status_code/text/json/
  header/ok`, the `Set-Cookie` folding into `cookies`, the `session`
  property (the three cases of the docstring, through
  `session_store().get(sid, keep_sid=True)`), `raise_for_status` with the
  Odoo error-page note extraction), `partition`/`shorten` (the
  `str.partition`/`textwrap.shorten` helpers), `Transport` (seam),
  `JsonRpcException` (+ the `OdooError` conversion keeping the code),
  `ResponseFuture`.
- `common_http/http_case.rs` (L2622-3073): `ServerProxy` (the url holder
  for the three `xmlrpclib.ServerProxy`), `HttpCase` (composition over
  `TransactionCase` + `Deref`/`DerefMut`; the class attributes as instance
  defaults), `set_up_class` (the ICP `set_str('web.base.url')` + flush;
  the class-context registration of `registry_test_mode` is a seam),
  `base_url`/`http_port`/`xmlrpc_url`, `set_up` (the logger target
  `module.Class.method`, the three proxies, the opener, the counter; the
  `_run_wkhtmltopdf__` patch in comments behind the monkeypatch seam),
  `allow_pdf_render` (the warning + body), `allow_requests` (release_test_lock,
  the key patch, the opener-cookie save/restore, the browser cookie),
  `parse_http_location`, `assertURLEqual`, `build_rpc_payload`, `csrf_token`
  (seam), `url_open` + `send_via_opener` (the `Opener.request` body:
  flushing_cursor → allow_requests → real send → the Response upgrade),
  `_wait_remaining_requests` (seam), `logout`/`update_session`/
  `update_session_context` (through `session_store`), `authenticate` (the
  full flow: session delete/new, get_default_session + db + _trace_disable,
  lang/host_id, session_extra, the user branch with the credential call,
  uid/login/session_token/context_get, the opener reset and the session_id
  cookie on HOST, the browser cookie), `fetch_proxy`/`make_fetch_proxy_response`,
  `browser_js` (the full body: registry.loaded warning, debug/watch/timeout
  adjustments, ChromeBrowser::new, allow_requests, flushing_cursor + the
  LIFO atexit order (browser cleanups, wait_remaining_requests, flushing
  exit), the bus.bus branch (seam), authenticate, the watch query params,
  screencaster start, cookies, cpu throttling (env or argument),
  navigate_to, `_wait_ready` assertTrue, `_wait_code_ok`, the failure
  re-raised through `fail`), `start_tour` (the code/ready/timeout/options
  building, `json_dumps` for the options, the res.users patches as seam),
  `profile` (the super() call, the router patch as seam),
  `get_method_additional_tags` (the super() tags + the config check, the
  source inspection as seam), `make_jsonrpc_request` (the payload,
  raise_for_status, the JsonRpcException mapping, the result unwrap), the
  `register_http_case_hooks!` macro, and the `HttpCaseBody<T>` type.

## Not ported (todo!() in code)
- `ChromeBrowser._open_websocket` — common.py:1949
  `websocket.create_connection` needs a websocket client crate (e.g.
  tokio-tungstenite); the `WsSocket` trait and the whole protocol machinery
  are ported and unit-tested against a mock socket. When the dependency
  lands, build the connection, check the 101 status and wrap it in a
  `WsSocket` whose `recv` times out after 10ms (the Python `settimeout(0.01)`).
- `HttpCase.csrf_token` — common.py:2750 references the undefined name
  `Request` (`Request.csrf_token(self)  # noqa: F821`): the Python method
  raises NameError when called (dead code in the tree); the port keeps the
  signature.
- `HttpCase._wait_remaining_requests` — common.py:2762 enumerates the
  `odoo.service.http.request` threads (`threading.enumerate` + the
  `processing_http`/`url` attributes) — a server-side thread registry
  (unit service-http).
- `HttpCase.browser_js`, bus branch — common.py:2946 patches
  `IrHttp._post_dispatch` and `WebsocketConnectionHandler.websocket_allowed`
  (odoo.addons.bus is not ported, and monkeypatching does not exist).
- `HttpCase.start_tour` — common.py:3024 patches
  `res.users.tour_enabled`/`_post_model_setup__`/`_compute_tour_enabled`
  (monkeypatching on the model class, unit base-res-users). The code/ready/
  timeout building before the seam is complete and derived from the Python.
- `HttpCase.profile` — common.py:3039 patches
  `odoo.http.router._get_profiler_context_manager` (unit http-routing, not
  in the unit shim); the super() profiler call runs first.
- `HttpCase.get_method_additional_tags` — common.py:3047
  `inspect.getsource(test_method)` (Rust functions have no readable
  source); the config-tag check is complete.
- `Transport.request` — common.py:2611 needs an xml-rpc client (no crate
  carries the xmlrpclib protocol); the flushing_cursor/allow_requests
  wrapper it will install is in the comment.

## Dropped (no Rust equivalent needed)
- `run(gen_func)` as a generator trampoline — the two coroutines it drove
  (`_get_heap`, `_check_form` of `_handle_console`) become spawned async
  tasks (the `run` name is kept for them); Python's future-chaining becomes
  plain `.await`s.
- `_preexec` (the posix `RLIMIT_AS` unlimited for Chrome 80+ pointer
  compression) — needs a libc resource call; the dev machine is Windows.
- `ChromeBrowser.signal_handler` (SIGXCPU) — posix signal machinery.
- the `websocket is None → SkipTest` gate of `__init__` — the port's
  websocket is the `WsSocket` seam; the real connection `todo!()` is the
  equivalent stop point.
- the `_websocket_request` assert on the receiver thread — no thread
  identities across the tokio runtime.
- the coverage `inspect.stack()` timeout bump of `browser_js` — no frame
  introspection.
- `HttpCase.browser = None` (class attribute) — no reader anywhere in the
  file (`browser_js` uses a local variable).
- `Opener.request`'s `assert self.test_case.opener == self` — identity by
  construction (one opener per case).
- `res.__class__ = Response` — the port builds `Response` directly around
  the wire data.
- the `xmlrpclib.ServerProxy(..., use_datetime=True)` flag — no xml-rpc
  client yet; the proxies keep their urls.
- `__slots__`-style Python attribute machinery and the `typing` imports.

## Deviations from the Python behaviour
- **Composition instead of inheritance**: `HttpCase` owns the
  `TransactionCase` (`pub txn`) and `Deref`/`DerefMut` chain to it (then
  BaseCase → TestCase), like the other units. The class attributes
  (`browser_size`, `touch_enabled`, `session`, `_logger`) are instance
  fields with the same defaults; `cls.xmlrpc_url` and `cls._logger` are
  derived on demand (`HttpCase::xmlrpc_url()`, the `logger_target` field).
  The per-class hooks go through the exported `register_http_case_hooks!`
  macro (same shape as `register_transaction_case_hooks!`).
- **Mock installation without monkeypatching**: the Python patches
  `requests.sessions.Session.send`; the port keeps the active mocks on a
  process-global `MOCK_STACK` and routes every reqwest-based send through
  `mock_client::send`, which walks the stack from the innermost mock and
  falls back to the real client. `with MockHTTPClient(...)` is
  `MockHTTPClient::enter()` (an `Arc` self) returning a guard whose drop is
  the `__exit__`.
- **The chrome plumbing is Arc-based**: `ChromeBrowser` wraps an
  `Arc<BrowserState>` (the Python shares the object with its receiver
  thread); `self.ws` deleted on connection loss is
  `Mutex<Option<Box<dyn WsSocket>>>`; `_responses`/`_frames` are Mutex maps.
  `SettableFuture` reproduces `concurrent.futures.Future` (set/set_exception/
  cancel/result(timeout)/exception, InvalidStateError on settled futures,
  CancelledError on cancelled ones).
- **No back-references**: `Opener` does not store the test case (the Python
  `self.test_case` would create a reference cycle) — the `Opener.request`
  body is `HttpCase::send_via_opener`. `Screencast` methods take the browser
  as an argument instead of `self.browser`. `Transport` stores only the
  cursor. `ChromeBrowser` stores `test_method_name` and calls the
  associated `HttpCase::fetch_proxy` instead of `self.test_case.fetch_proxy`.
- **The websocket seam**: `WsSocket::recv` returning `Ok(None)` is the
  contract for `websocket`'s 10ms timeout; `WsError::{Timeout, Closed, Other}`
  maps `WebSocketTimeoutException`, `WebSocketConnectionClosedException`/
  `ConnectionResetError` and the rest.
- **`_spawn_chrome` kills instead of terminating** (`std::process` has no
  SIGTERM; the Python terminates then kills after 5s) and the psutil
  descendants sweep (`main.children(recursive=True)`) is not ported — the
  main process only, with the chrome-log-level drop when it survives the
  grace period.
- **`terminate_chrome` / the receive loop take the `Child` out of its Mutex
  for the awaits** (a guard across an await point is not Send).
- **Base64/uuid/tempfile stand-ins**: the crate's dependency list carries no
  `base64`/`uuid`/`tempfile`; `encoding.rs` implements the two codecs and a
  `uuid4_str` (time+pid+counter entropy, version-4 shape — only uniqueness
  is required of it), and `temp_directory` creates a unique temp dir (the
  cleanup is registered on the ExitStack like `TemporaryDirectory`).
- **`Response.raise_for_status`** maps requests' HTTPError (message +
  `add_note(shorten(...))`) onto a single `OdooError::internal` message;
  `shorten` approximates `textwrap.shorten` (whitespace collapsed, word
  boundary, the ` [...]` placeholder).
- **The opener cookie jar** keeps `domain`/`path` per cookie; a cookie with
  no/empty domain is always sent, otherwise the host must match, and the
  per-request cookies override the session ones (requests' merge order).
- **`authenticate` runs the real `_check_credentials`** — the Python patches
  it to skip the hash rounds; monkeypatching on the model class does not
  exist (unit base-res-users). The rest of the flow (session bookkeeping,
  cookies) is complete; `res.users.authenticate`/`context_get` go through
  the ORM `Records::call`.
- **`fetch_proxy`/`make_fetch_proxy_response` return `Object`s** (the dicts
  the Fetch.fulfillRequest params carry); `fetch_proxy` is an associated
  function (the Python one uses no instance state beyond the logger).
- **CDT value rendering**: `str(value)` is `Value::to_string()` and
  `repr(string)` is `Value::py_repr()` (so the array/object previews render
  with Python's quoting, like `console_formatter`'s consumers expect).
- **`--v` verbosity** — `int(os.environ.get(...))` raises on garbage in the
  Python; the port surfaces the same error instead of defaulting.
- **`browser_js` LIFO teardown**: the `atexit` stack is expressed in the
  body order (the browser cleanups, then `_wait_remaining_requests`, inside
  the flushing_cursor body) — the flushing_cursor exit runs last exactly
  like the Python `ExitStack` order.
- **Tests touching process-global state are serialized or isolated**: the
  `ODOO_BROWSER_LOG_VERBOSITY` tests take a shared lock, the
  `ODOO_BROWSER_BIN`/screenshots tests use unique temp paths and restore
  the state, and the screencast/save tests set the thread dbname
  (`set_thread_dbname`) instead of relying on the configuration.

## Dependencies added
- none (only crates already listed in `crates/core/odoo-tests/Cargo.toml`).

## For the integrator
- **A websocket crate** (e.g. `tokio-tungstenite`) is the one missing
  library: implement `ChromeBrowser::_open_websocket`'s
  `websocket.create_connection` step (JSON version/target discovery is
  already ported), wrap the connection in a `WsSocket` whose `recv` times
  out after 10ms and maps the closed states, and every Chrome flow
  (`ChromeBrowser::new`, `browser_js`, `_receive_events`, the screencast)
  runs as ported. The `for_test` constructor + `RecordingSocket` (in
  `screencast::tests`) show the expected socket contract.
- **`encoding.rs` stand-ins**: when the `base64`/`uuid` crates are added to
  the crate's `Cargo.toml`, replace `a2b_base64`/`b64encode`/`uuid4_str`
  with `base64::engine::general_purpose::STANDARD` and
  `uuid::Uuid::new_v4()` (same call sites; the module docstring says so).
- **`flushing_cursor` (unit tests-common, seam of orm-core)** gates every
  request path (`send_via_opener`, `authenticate`'s no-browser branch,
  `browser_js`'s body): until it lands, `url_open`/`make_jsonrpc_request`
  panic with the seam marker — the two
  `#[should_panic(expected = "TODO(port)")]` tests pin that; they flip to
  real flows once the seam is filled.
- **`BlockedRequest` + the mock stack**: `BaseCase._request_handler`
  (tests-common seam) should route the test-mode HTTP client through
  `mock_client::send` (the interception point of the patched
  `Session.send`) and raise `BlockedRequest` for non-allowed hosts — the
  type is exported here.
- **`register_http_case_hooks!(class_key)`** is exported for the addon
  tests (`HttpCase::set_up_class` is registered like
  `TransactionCase`'s; `tearDownClass` is the base no-op, like the Python
  which registers none for HttpCase).
- **`Transport::request`** needs an xml-rpc client (or an RPC-by-name
  story) to serve the `xmlrpc_common`/`xmlrpc_db`/`xmlrpc_object` proxies
  that `set_up` builds.
- **`HttpCase.set_up_class`** reads the class resources via
  `class_cr`/`class_registry` (set by `TransactionCase.set_up_class`) and
  calls `env.model("ir.config_parameter").call("set_str", ...)` — it runs
  only after `BaseCase.set_up_class`'s psutil seam (tests-common) is
  filled, like every other class hook.
- **Tests**: 64 `#[test]`/`#[tokio::test]` functions in the unit's files
  (including 2 `#[should_panic(expected = "TODO(port)")]` seam markers and
  the mock-socket chrome handler tests); no test starts Chrome or touches
  the network — `u.cmd tests-http test`: 186 passed / 0 failed / 1 ignored
  (the ignored one is tests-common's PostgreSQL test), zero warnings.

## Integration pass (tests-integration)
- `_request_handler` is the real handler: `Opener::real_send` routes the
  mock-stack fallback through `BaseCase::_request_handler`
  (`common_http::url_utils::SplitResult::hostname()` added for the
  `url.hostname` comparison) — localhost/`file:` requests reach
  `Opener::wire_send` (now `pub(crate)`), anything else raises
  `BlockedRequest` (as an `OdooError::Internal` with the `BlockedRequest:`
  marker; `mock_client::is_blocked_request` matches it).
- `_wait_remaining_requests` is complete over
  `odoo_service::server_threaded::enumerate_threads` + `dumpstacks` (the
  `thread.url` log attribute has no `ThreadMeta` equivalent — `<UNKNOWN>`).
- `register_http_case_hooks!` marks the class as a TransactionCase
  subclass (the flushing_cursor isinstance gate), and `allow_requests`
  keeps the current-test snapshot's `http_request_key` /
  `http_request_allow_all` in sync (the request threads read the snapshot).
- `ChromeBrowser::stop` takes the `ExitStack` out of its mutex for the
  await (the Send-future requirement the integration exposed).
- The flushing-cursor seam markers of `url_open` / `make_jsonrpc_request`
  became gate tests: the flows now reach the
  `isinstance(current_test, TransactionCase)` gate of `flushing_cursor`
  and error with it; the simulate-commit region behind the gate is the
  remaining `odoo_orm::test_support` seam.
- Unchanged seams: the websocket client (`_open_websocket`), the xml-rpc
  client (`Transport::request`), `csrf_token` (dead Python),
  the bus branch, `start_tour`, `profile`, `get_method_additional_tags`
  (`inspect.getsource`).
