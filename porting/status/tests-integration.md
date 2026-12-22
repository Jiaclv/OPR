# tests-integration
- Crate: odoo-tests (`crates/core/odoo-tests`)
- Source: the crate-level integration pass over `odoo/tests/*` (units tests-core, tests-case, tests-common, tests-http, tests-form)
- Status: complete (the crate compiles and tests green; the seams whose lower-crate features still do not exist stay `todo!()` — see "Not ported")
- Verified: `c.cmd check -p odoo-tests` — zero errors, zero warnings; `c.cmd test -p odoo-tests --no-fail-fast` — 221 passed / 0 failed / 1 ignored (the PostgreSQL one of tests-common), 4 doc-tests ignored.

## Integration pass (what was connected)
- `suite.rs` — the runner (`TestSuite.run`, suite.py:41-87) is complete:
  `_handleClassSetUp_base` / `_tearDownPreviousClass_base` delegate to
  `crate::case::handleClassSetUp` / `crate::case::tearDownPreviousClass`
  (the full class-machinery bodies of tests-case), and
  `_createClassOrModuleLevelException` delegates to
  `crate::case::create_class_or_module_level_exception` (the SkipTest
  branch). The run loop now: sets/clears the `current_test` global,
  runs the per-class hooks once per class change, skips the tests of a
  class whose setUpClass failed, applies the `_retry` flag
  (`ODOO_TEST_FAILURE_RETRIES` retries, `no_retry` disabling), runs the
  soft-fail + `lower_logging(25, INFO)` attempt with `result.had_failure`
  / `quiet_log.had_error_log()` before the final one, re-creating the test
  instance between retries (the selection state stays on the entry), and
  disables auto-retry after a failed final attempt.
  - The runner stores a `crate::case::TestCase` per entry (the tests-case
    contract): registry/cursor/environment come from the class resources
    (`set_class_registry` / `set_class_cr` / `set_class_env`, filled by
    `TransactionCase.set_up_class`), falling back to the no-database
    environment (`Registry::init` + detached cursor/env) of a plain
    TestCase. `TestCase::from_entry` now inherits the entry's selection
    state (`test_params` / `test_modules`) — the port of the Python
    copies of suite.py:76-77.
  - New tests pin the loop: results/failure recording (including an
    `as_test_fn!` body over `&mut TestCase`), the current-test bind/clear,
    the hooks run once per class, the class-setup failure reported on an
    `_ErrorHolder` with the tests skipped, and `no_retry`.
- `case.rs` — `TestContext::as_any` (the downcast hook) + the
  [`crate::as_test_fn!`] macro (a `TestFn` is a plain fn pointer, a
  capturing closure cannot coerce, so the body path is inlined into a
  non-capturing closure); `TestCase.id` (the `id(self)` stand-in the
  `current_test is not self` check compares); `canonical_tag_of`
  (the tag of an entry before the instance exists); `from_entry` inherits
  the selection state.
- `common/helpers.rs` — the `odoo.modules.module.current_test` global of
  the Python (module.py:113) is now the crate-local `CurrentTest` snapshot
  (`current_test()` / `set_current_test()`): identity (`TestCase.id`),
  class key, canonical tag, and the live `http_request_key` /
  `http_request_allow_all` the request threads read. It lives in this
  crate because the layering forbids odoo-modules from referencing the
  tests types (see Deviations). The snapshot's
  `assert_can_open_test_cursor` is the cookie check of `assertCanOpenTestCursor`
  (the `request.httprequest.cookies` read is the parsed Cookie header of
  `odoo_http`); `isinstance(request, Mock)` is dropped (no Mock machinery).
  - `release_test_lock` re-acquire failure reports the current tag and
    exits (the Python `exit(...)`, the `get_db_name` precedent).
  - `flushing_cursor`: the `isinstance(current_test, TransactionCase)`
    gate (via the class registration), the `_disable_flushing_cursor`
    branch and the no-transaction branch (`Transaction::current(cr)` +
    `cr.flush()`) run; the simulate-commit region (common.py:191-235)
    stays `todo!()` — see below. `disable_flushing_cursor()` getter added.
  - `new_test_user` creates through the real `Records.create` (orm-crud
    landed); `RecordCapturer` snapshots through the real
    `Records.search(domain, order='id')` (orm-search landed).
- `common/base_case.rs`:
  - `set_uid` fills `transaction.default_env` through the new
    `Transaction::set_default_env` (odoo-orm 78374619).
  - `with_user` searches through the real `Records.search`.
  - `debug_mode` binds a real `Request` (db/env/session with `debug='1'`)
    to `odoo_http::root::with_request` — the Mock of the Python, in the
    only shape the port can build (see Deviations).
  - `assertCanOpenTestCursor` is complete: the `current_test is not self`
    identity check, the request-context return, the cookie check.
  - `_field_digits` resolves a `decimal.precision` name through
    `odoo_orm::fields_numeric::float_get_digits` (orm-fields landed).
  - `set_up_class` runs its tail (the psutil sweep and the mock-patcher
    sweep have no port equivalent — see Deviations); the class resources
    gained `set_class_env` / `class_env` (the `cls.env` of the Python).
  - `_request_handler` is the real handler (below the mock stack — see
    `common_http`).
- `common/transaction_case.rs` — `set_up_class` stores the class
  environment; the registration macros
  (`register_transaction_case_hooks!`, `register_http_case_hooks!`) mark
  their classes as TransactionCase subclasses
  (`is_transaction_case_class`) for the flushing_cursor isinstance gate.
- `common/decorators.rs` — `users` runs the real
  `search_fetch([('login', 'in', ...)], ['login'], order='login')` with
  `with_context(active_test=False)` (orm-search landed).
- `common_http/opener.rs` — `Opener::real_send` routes the mock-stack
  fallback through `BaseCase::_request_handler` (the patched
  `Session.send` of the Python): localhost/`file:` requests go to the wire
  client (`Opener::wire_send`, now `pub(crate)`), anything else raises
  `BlockedRequest` (as an `OdooError::Internal` carrying the
  `BlockedRequest:` marker — `mock_client::is_blocked_request` is the
  `except BlockedRequest` test).
- `common_http/http_case.rs` — `_wait_remaining_requests` is complete
  over `odoo_service::server_threaded::enumerate_threads` (the
  `processing_http` threads named `odoo.service.http.request.*`) +
  `odoo_tools::misc::dumpstacks` (the `thread.url` attribute the Python
  logs has no `ThreadMeta` equivalent — logged as `<UNKNOWN>`); the
  `register_http_case_hooks!` macro marks the class TransactionCase;
  `allow_requests` keeps the snapshot's http-request key in sync.
- `common_http/chrome.rs` — `stop` takes the `ExitStack` out of its mutex
  for the await (the Send-future requirement the integration exposed).
- `common_http/url_utils.rs` — `SplitResult::hostname()` added (the
  `urllib.parse.SplitResult.hostname` the `_request_handler` compares).
- `test_cursor.rs` — `TestCursor::new` is complete except the flushing
  enter's simulate-commit branch: the `current_test` assert
  (`'Test Cursor without active test ?'`), the cookie check, the
  `test_cursor_lock_timeout`, the machinery (`new_unchecked` gained the
  `current` snapshot parameter for the second assert), the disabled and
  no-transaction branches of the flushing enter (their exit is a no-op in
  the Python generator), and the `when_closed` store. The machinery stays
  unit-testable (the tests call `new_unchecked` without a current test).
- `shell.rs` — the `odoo.cli.COMMAND != 'shell'` check runs through
  `odoo_service::cli_command::COMMAND`; the `server.httpd` / `http_spawn()`
  seam remains (see below).
- `test_module_operations.rs` — the faketime-seam message updated
  (`odoo-modules::db::_check_faketime_mode` exists but is private).
- `Cargo.toml` — added `odoo-service = { path = "../odoo-service" }`
  (for `cli_command::COMMAND` and `server_threaded::enumerate_threads`),
  `http = { workspace = true }` and `bytes = { workspace = true }` (for
  the `debug_mode` request builder); all three already existed in
  `[workspace.dependencies]` or as peer-crate paths (odoo-service as an
  explicit path entry — it is a workspace member, so no version was
  needed).

## Not ported (todo!() in code — the remaining gaps, all outside this crate)
- `helpers.flushing_cursor` simulate-commit region (common.py:191-235) and
  the `TestCursor::new` flushing enter for cursors with a transaction —
  needs odoo-orm to expose, e.g. as an `odoo_orm::test_support`:
  (1) a way to run `Transaction::committing()` without the pending
  savepoint states (the Python replaces `_state_stack__` with `[]` and
  restores it — `state_stack` is `pub(crate)` and `committing_tx`
  `debug_assert!`s it empty);
  (2) the `cr._closing` flag of `Cursor` (no equivalent field);
  (3) the ormcache parent-layer setup around the registry caches
  (`ormcaches` / `registry_caches` are `pub(crate)`).
  `Transaction::committing` itself is public and is the body the port
  will call with a no-op commit.
- `BaseCase.assertQueries` (common.py:829) — needs a query-recording hook
  on `odoo::sql_db::Cursor` (the Python patches `Cursor.execute`) and the
  `registry.unaccent` identity patch (odoo base crate).
- `BaseCase.registry_test_mode` (common.py:1128-1137) — needs an odoo-orm
  test-cursor mode (patching `registry.cursor` / `Registry._lock` /
  `setup_signaling` is monkeypatching on odoo-orm types).
- `BaseCase.get_method_additional_tags` / `HttpCase.get_method_additional_tags`
  — `inspect.getsource` has no Rust equivalent (the config-tag checks run).
- `can_import` — `importlib.import_module` is compile-time in the port.
- `FreezeTime::start/stop`, `mock_datetime_and_now` — freezegun.
- `TransactionCase.allow_pdf_render` — the
  `ir.actions.report._run_wkhtmltopdf__` monkeypatch (unit
  base-ir-actions-report).
- `ChromeBrowser._open_websocket` — needs a websocket client crate
  (e.g. tokio-tungstenite); the whole protocol machinery is ported and
  tested against a mock socket.
- `HttpCase.csrf_token` — the Python references an undefined `Request`
  (dead code raising NameError).
- `HttpCase.browser_js` bus branch — the bus addon is not ported.
- `HttpCase.start_tour` — the res.users tour monkeypatches (unit
  base-res-users).
- `HttpCase.profile` — the `odoo.http.router._get_profiler_context_manager`
  patch (no reader in odoo-http yet); the `super().profile(...)` call runs.
- `Transport::request` — no xml-rpc client crate exists yet.
- `shell.run_tests` — `server.httpd` / `server.http_spawn()`: the threaded
  server of odoo-service has no global handle (`start()` builds it
  locally); the COMMAND check and the body below are complete.
- `test_module_operations.parse_args` — argparse; `test_standalone`'s
  `_check_faketime_mode` — the function is ported in `odoo-modules::db`
  but private (`pub(crate)`); make it `pub`.
- `form.rs` `get_view_refs` — `ir.ui.view._get_view_refs(node)` needs an
  XML-node argument convention in the ORM (unit orm-access).

## Dropped (no Rust equivalent needed)
- `isinstance(request, Mock)` branches (assertCanOpenTestCursor /
  debug_mode) — no Mock machinery; `debug_mode` builds a real `Request`.
- the `warnings.catch_warnings()` of the retry loop — no warnings
  machinery (`lower_logging` covers the quiet-log part).
- the 'Wrong request stack cleanup.' check of `debug_mode` — the
  `with_request` scope restores the previous state by construction.
- the unittest.mock patcher sweep of `BaseCase.setUpClass` and the psutil
  child-process sweep — no mock/psutil machinery (the rest of setUpClass
  runs, so the TransactionCase/HttpCase class hooks work end to end).
- `thread.url` in `_wait_remaining_requests` logs — `ThreadMeta` carries
  no url; logged as `<UNKNOWN>` (the Python `getattr(thread, 'url',
  '<UNKNOWN>')` default).

## Deviations from the Python behaviour
- **`odoo.modules.module.current_test` lives in this crate** (`common/
  helpers.rs`, the `CurrentTest` snapshot) instead of odoo-modules: the
  Rust layering forbids the lower crate from referencing the tests types
  (the Python global holds the TestCase instance; the port stores the
  snapshot the readers need — identity, class key, canonical tag, live
  http-request state). The integrator should reconcile this when
  modules-loading lands (odoo-modules cannot hold it either; the global
  would move to whichever crate the tests and the server share — e.g. the
  odoo base crate with a downgraded payload type).
- The runner stores a plain `TestCase` per entry: the per-instance
  `set_up` overrides of the composed classes (BaseCase/TransactionCase/
  HttpCase) are NOT re-created per entry by the runner — the class-level
  setup runs through the registered `ClassHooks` (setUpClass), and a test
  needing the subclass surface writes its body over `&mut TestCase` /
  `&mut dyn TestContext` (`as_test_fn!`). Python's `test(result)` would
  run the subclass `setUp`; making the runner build the concrete wrapper
  types needs a per-entry case factory plus a set_up hook on the
  `TestCase` machinery (the subclass state is not reachable from a
  `&mut TestCase` hook — documented as the next wave's design task).
- `_request_handler` is installed unconditionally below the mock stack
  (the Python patches `Session.send` only for `standard`/`click_all`
  classes); the port's opener already only runs in test flows, and the
  `standard`/`click_all` condition cannot gate a global.
- `BlockedRequest` surfaces as `OdooError::Internal` with the
  `BlockedRequest: ` message prefix (no ConnectionError variant in the
  error enum); `mock_client::is_blocked_request` matches it.
- The retry re-creation rebuilds the case from the entry (the params come
  from the entry, not from a `getattr` copy) — behaviourally identical.
- `TransactionCase.setUpClass` stores the class env; the
  `cls.env.transaction._wrote__ = True` isolation write still has no
  public setter (odoo-orm keeps `wrote` behind its `pub(crate)` lock) —
  noted for the integrator.
- The test-cursor savepoint/READ ONLY statements still go through
  `Cursor::execute_raw` and are counted by the global `sql_counter`
  (tests-case deviation, unchanged).

## Dependencies added
- `odoo-service` (path, workspace member) — `cli_command::COMMAND` and
  `server_threaded::enumerate_threads`.
- `http`, `bytes` (`{ workspace = true }`) — the `debug_mode` request
  builder. No new workspace-level dependency.

## For the integrator
- odoo-orm: the flushing_cursor/test-cursor simulate-commit support
  (an `odoo_orm::test_support` with the state-stack swap, the `cr._closing`
  flag and the ormcache parent layers — exact list above), a public
  `wrote` setter (`cls.env.transaction._wrote__ = True` of
  TransactionCase.setUpClass), a test-cursor mode on `Registry::cursor`
  (`registry_test_mode`), a `pub` on `odoo-modules::db::
  _check_faketime_mode`.
- odoo (base crate): a query-recording hook on `Cursor` + the
  `registry.unaccent` identity hook (`assertQueries`).
- odoo-service: a global handle on the running threaded server
  (`server.httpd` / `http_spawn()` of shell.py).
- odoo-http: a profiler-context-manager hook on the router
  (`HttpCase.profile`).
- A websocket client crate + an xml-rpc client for the two remaining
  transport seams (chrome `_open_websocket`, `Transport::request`).
- The addons' tests should write their bodies over `&mut TestCase`
  (`as_test_fn!`) or `&mut dyn TestContext`, register their classes with
  the three macros, and hand `loader.make_suite` their `tests()` exports;
  the runner then needs no further wiring for plain/TestCase classes.
