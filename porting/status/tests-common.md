# tests-common
- Crate: odoo-tests (`crates/core/odoo-tests`)
- Source: `odoo/tests/common.py` (L1-372, L565-1530, L3076-3215; L373-562 and L1533-3073 are unit tests-http)
- Status: complete (the cross-unit seams are `todo!()` — see "Not ported"; verified: `u.cmd tests-common check` clean, `u.cmd tests-common test` 122 passed / 0 failed / 2 ignored)

## Ported
- `common.rs`: the entry module — `#[path]` submodule split (`common/helpers.rs`,
  `common/base_case.rs`, `common/cross_module.rs`, `common/matchers.rs`,
  `common/transaction_case.rs`, `common/decorators.rs`) and the re-exports.
- `common/helpers.rs` (L1-372): the module constants (`HOST`, `ADMIN_USER_ID`,
  `CHECK_BROWSER_SLEEP`/`CHECK_BROWSER_ITERATIONS`/`BROWSER_WAIT`,
  `DEFAULT_SUCCESS_SIGNAL`, `TEST_CURSOR_COOKIE_NAME`, `DISABLE_TIMEOUTS` as a
  `LazyLock`, `IGNORED_MSGS` as a `LazyLock<Regex>`, the `_logger` target
  `odoo.tests.common`), `log_importing_test_framework` (the import-time log,
  with `odoo.cli.COMMAND` as a parameter), `get_db_name` (+ the
  `threading.current_thread().dbname` thread-local and `set_thread_dbname`),
  the `standalone_tests` registry (`STANDALONE_TESTS`, re-using the
  `StandaloneTests`/`StandaloneFn`/`StandaloneScript` types of
  `test_module_operations.rs`) + the `standalone` decorator,
  `_registry_test_lock` (`REGISTRY_TEST_LOCK`, re-using `TestCursorLock` which
  already exposes `count()`, acquired on first use like the Python's
  import-time acquire), `_disable_flushing_cursor` +
  `set_disable_flushing_cursor`, `release_test_lock`, `flushing_cursor`,
  `test_xsd` (+ `test_xsd_apply` / `XsdSourceFn`), `new_test_user` (the value
  building complete: `Command.set` group_ids, default name/password/email,
  company_ids `(4, id)`), `loaded_demo_data`, `RecordCapturer`
  (enter/exit/records), `ContextManager` + `_enter_context`,
  `_normalize_arch_for_assert`.
- `common/base_case.rs` (L565-1184): the class attributes as statics
  (`_registry_patched`, `_registry_readonly_enabled`,
  `test_cursor_lock_timeout()`, plus the class resources `cls.registry` /
  `cls.cr` keyed by `ClassKey`), the `__init_subclass__` helpers
  (`DEFAULT_TEST_TAGS`, `default_test_tags`, `test_module_of`), `DummyRLock`
  (+ `acquire_guard`), `BaseCase` (composition over `case::TestCase` + `Deref`
  /`DerefMut`; `from_case`/`new`), `setUpClass` (seam),
  `forbidden_registry_new`, `_request_handler` (seam), `setUp`, `cursor`,
  `uid` / `set_uid` (seam), `ref_` / `browse_ref`, `enterContext` /
  `enterClassContext`, `with_user`, `debug_mode` (seam), `_raises_context` /
  `assertRaises` / `assertRaisesRegex` (the savepoint wrapper with the
  release-on-caught / rollback-on-propagated semantics), `assertQueries`
  (seam), `assertQueryCount`, `assertRecordValues` (the `Cell` = `Value` |
  `Approx` row model), `assertItemsEqual`, `assertTreesEqual`,
  `_assertXMLEqual` / `assertXMLEqual` / `assertHTMLEqual`, `profile`,
  `file_read`, `new_test_cursor` (the `_patched_cursor`), `registry_test_mode`
  (seam), `set_registry_readonly_mode`, `assertCanOpenTestCursor` (seams),
  `get_method_additional_tags` (seam).
- `common/cross_module.rs` (L1187-1197): `CrossModule` (`_callTestMethod`
  returns the modules the body sees through `TestContext::test_modules`,
  `_get_canonical_tags_params` / `get_canonical_tag` with `module = None`).
- `common/matchers.rs` (L1200-1302): `Like` (+ reflected `PartialEq<Like> for
  str/&str`, `py_repr`), `QueryLike` (`_stripped`, `__hash__` = hash of the
  stripped value), `WhitespaceInsensitive` (`Eq` + `Hash` on the normalized
  value, reflected comparisons with `str`), `Approx` + `Rounding`
  (precision_digits / precision_rounding / `res.currency` recordset,
  `compare()` for the static forms and the async `eq_value()` for the currency
  form, `py_repr`).
- `common/transaction_case.rs` (L1305-1530): `TransactionCase` (composition
  over `BaseCase` + `Deref`/`DerefMut`; `from_base`/`new`), the class-wide
  savepoint (`cls.savepoint` keyed by `ClassKey`, shared across instances,
  created by the first `setUp`, `sp.close(rollback=False)` at class cleanup,
  `sp.rollback()` per test), `_gc_filestore` (dynamic `ir.attachment` call),
  `setUpClass` (seams), `forbidden_cursor_operation`, `setUp` (the
  `_check_registry_lock` cleanup, the savepoint lifecycle), `mock_datetime_and_now`
  (freezegun seam, `parse_datetime` for `to_datetime`), the
  `registry_test_mode` override (wraps the base one with `flushing_cursor`),
  `enter_registry_test_mode` (deprecated alias), `allow_pdf_render` (seam),
  and the `register_transaction_case_hooks!` / `register_base_case_hooks!`
  macros for the `case::ClassHooks` registry.
- `common/decorators.rs` (L3076-3215): `no_retry` / `retry_enabled` (the
  `_retry` flag keyed by class), `users` (+ `UsersFn`), `warmup`,
  `can_import` (todo), `tagged` (the include/exclude set algebra + the
  at_install ^ post_install warning), `FreezeTime` +
  `freeze_time_set_class` / `class_freeze_time` (the class-decoration form of
  `freeze_time.__call__`).

## Not ported (todo!() in code)
- `BaseCase.setUpClass` — common.py:635-641 sweeps the leftover child
  processes with psutil (not a dependency of this crate); the rest of the
  body (the `Session.send` patch, the patcher sweep, the `Registry.new` patch)
  is complete in comments behind the seam.
- `BaseCase._request_handler` — common.py:616 patches
  `requests.Session.send` (no requests-session monkeypatch in the port;
  `BlockedRequest` is unit tests-http).
- `BaseCase.set_uid` — common.py:686 sets `transaction.default_env` (private
  in `odoo_orm::environments`, unit orm-core).
- `BaseCase.with_user` — common.py:754 uses `Records.search` (unit
  orm-search); the save/restore of the old uid/env is complete.
- `BaseCase.debug_mode` — common.py:768-778 builds the Mock request and sets
  `odoo.http.request_var` (unit http-core); the flush/invalidate pairs are
  complete.
- `BaseCase.assertQueries` — common.py:829-848 patches `Cursor.execute` and
  `registry.unaccent` to record the actual queries (no monkeypatching; needs a
  query-recording hook on `Cursor`, unit odoo base crate). The `QueryLike`
  comparisons it feeds are ported and tested.
- `BaseCase.get_method_additional_tags` — common.py:1181
  `inspect.getsource` to detect `assertQueryCount` in the method body (Rust
  functions have no readable source); the config tag check is complete.
- `BaseCase.assertCanOpenTestCursor` — common.py:1147 reads
  `odoo.modules.module.current_test` (unit modules-loading); common.py:1161
  reads the test_cursor cookie from the raw request (unit http-core). The
  cookie-vs-key comparison and the log are complete.
- `BaseCase.registry_test_mode` — common.py:1128-1137 patches
  `registry.cursor` / `Registry._lock` / `registry.setup_signaling`
  (monkeypatching does not exist; needs odoo_orm support for a test-cursor
  mode). `new_test_cursor` (the `_patched_cursor`) is complete and calls
  `TestCursor::new` (tests-case's seam).
- `helpers.flushing_cursor` — common.py:177 asserts
  `isinstance(current_test, TransactionCase)` (unit modules-loading);
  common.py:185-235 mutates the transaction internals (`_state_stack__`,
  `ormcaches`, `registry_caches`, `committing()`) which
  `odoo_orm::environments` does not expose yet (unit orm-core). The
  no-transaction and disabled branches are complete.
- `helpers.release_test_lock` — common.py:165 reads
  `current_test.canonical_tag` (unit modules-loading) to report
  "Could not re-acquire the registry lock" and exit; the
  release/re-acquire-with-60s-timeout flow is complete.
- `helpers.new_test_user` — common.py:312 `Records.create` (unit orm-crud);
  the whole value building is complete and unit-tested.
- `RecordCapturer` — common.py:323/329/334 `Records.search` (unit orm-search);
  the diff (`difference`) logic is complete.
- `BaseCase._field_digits` — common.py:991 `Float.get_digits` with a
  `decimal.precision` name (unit orm-fields-1); the static `Pair` digits are
  complete.
- `TransactionCase.setUpClass` — the registry-sequence resets
  (`reset_registry` cleanups: `Registry` is a shared `Arc` without interior
  mutability) and the `_signal_changes` / `get_sequences` patches (unit
  orm-registry to expose), `cls.env.transaction._wrote__ = True` (private,
  unit orm-core), the `_crypt_context` patch (unit base-res-users). The class
  resources (`cls.registry` / `cls.cr`), the cursor-close cleanup,
  `check_cursor_stack` and the class environment are complete.
- `TransactionCase.setUp` — the `reset_registry` per-test cleanup (same Arc
  reason) and the precommit/postcommit/prerollback/postrollback callback
  snapshots (`Callbacks` has no func-snapshot accessor, unit odoo base crate).
  The savepoint lifecycle and the lock check are complete.
- `TransactionCase.mock_datetime_and_now` — common.py:1483 `freeze_time(...)`
  and the `env.cr.now` patch (freezegun has no port equivalent; Cursor methods
  cannot be patched); the `to_datetime` parse is complete.
- `TransactionCase.allow_pdf_render` — common.py:1521-1529 patches
  `ir.actions.report._run_wkhtmltopdf__` (monkeypatching on the model class,
  unit base-ir-actions-report); the registry_test_mode entry and the
  cookie/release flow are complete in comments.
- `FreezeTime::start` / `FreezeTime::stop` — freezegun's time freezing (no
  time-mocking dependency in the port).
- `can_import` — `importlib.import_module` (the port links its dependencies
  statically; optional-dependency checks are compile-time).

## Dropped (no Rust equivalent needed)
- `RegistryRLock` — merged into `TestCursorLock` (test_cursor.rs), which
  already exposes `count()`; kept as a type alias.
- `patch` / `classPatch` / `startPatcher` / `startClassPatcher` —
  unittest.mock monkeypatching has no Rust equivalent; the specific patches
  are listed above as seams with `forbidden_registry_new` /
  `forbidden_cursor_operation` kept as helpers.
- `check_remaining_patchers` (setUpClass) — the
  `unittest.mock._patch._active_patches` sweep.
- the `registry_test_mode` bus `db_connect` patch — `odoo.addons.bus` is not
  ported.
- `TransactionCase.muted_registry_logger` — dead class attribute in the Odoo
  tree (no reader anywhere) and no `mute_logger` in the port.
- the import-time side effect of the module (common.py:95-102) — became
  `log_importing_test_framework(command)`; a Rust module has no import-time
  code, the caller passes `odoo.cli.COMMAND` (unit cli).
- `BaseCase.__init__`'s `addTypeEqualityFunc(etree._Element, assertTreesEqual)`
  (+ the `html.HtmlElement` one) — the equality table is keyed by `Value`
  variants and XML trees are not `Value`s; the trees are compared through
  `assertXMLEqual` / `assertTreesEqual` directly.
- `self.maxDiff` (common.py:1047) and the `difflib.unified_diff` /
  `pprint.pformat` fallback of `assertRecordValues` (common.py:1006-1017) —
  unittest message-length machinery; the port reports the reprs of both rows.
- `patch('random.random', lambda: 1)` in `assertQueryCount` and the
  `inspect.stack()[2]` caller info — no random-module monkeypatch, no frame
  introspection; the port reports the test description instead.
- `typing.cast('Cursor', cls.cr).close` — the cast is a no-op in the port
  (the cleanup keeps the `close` call).
- the `safe_whitelist` registrations (common.py:3220-3227) — safe_eval
  whitelist machinery for `freezegun`/`TestCursor`/`Mock` classes, most of
  which do not exist in the port; belongs to the tools-safe_eval scope.
- `freezegun.freeze_time = freeze_time` (common.py:3218) — module-level
  monkeypatch of a Python library.
- `__slots__` declarations (`QueryLike`, `WhitespaceInsensitive`) — Python
  attribute-storage machinery.

## Deviations from the Python behaviour
- **Composition instead of inheritance**: `BaseCase` owns the
  `case::TestCase` machinery (`pub case`), `TransactionCase` owns the
  `BaseCase` (`pub base`), and `Deref`/`DerefMut` chain the call surface
  (`TransactionCase -> BaseCase -> TestCase`). Overridable points are plain
  methods (`set_up` chains the parent's), and the per-class
  `setUpClass`/`tearDownClass` go through the `case::ClassHooks` registry via
  the exported `register_transaction_case_hooks!` /
  `register_base_case_hooks!` macros (a `fn`-pointer `ClassHooks` field cannot
  capture, so the macros inline the class key into non-capturing closures).
- **Context managers are body-closures**: `with self.<cm>(): body` is
  `<cm>(..., body)` where `body` is the generic
  `impl for<'a> FnOnce(&'a mut BaseCase) -> BoxFuture<'a, OdooResult<T>> +
  Send` (a `CaseBody<T>` fn pointer satisfies it). `users` and
  `assertQueryCount` additionally take `&mut OdooTestResult` explicitly —
  the Python reads it through `self._outcome` (the same explicit shape as
  `case.rs`'s `sub_test`).
- **Decorators return `impl Fn`**: `users`, `warmup` and `test_xsd` wrap their
  function in a closure, which cannot coerce to a `fn` pointer;
  `test_xsd_apply` is the `fn`-pointer-callable body of `test_xsd`.
- **Class-level state is keyed by `ClassKey`** in process-global statics (the
  `case.rs` `ClassState` convention): `_registry_patched`,
  `_registry_readonly_enabled`, `test_cursor_lock_timeout` (a function over
  `DISABLE_TIMEOUTS`, evaluated on first use like the other Lazy statics),
  `cls.registry` / `cls.cr` (class resources),
  `cls.savepoint` (the shared savepoint), `arg.freeze_time`, `arg._retry`.
  Every test of this module uses private class keys — the class-level state is
  shared process-wide.
- `_registry_test_lock` is acquired on first use (Python: at import time).
- `assertRaises`/`assertRaisesRegex` take the body as an `impl FnOnce` bound
  and return `Ok(err)` / `Err(err)` exactly like `case.rs`'s guard, with the
  savepoint released when the expected exception was caught and rolled back
  when the assert propagated (the `ExitStack`/`push(pop_all())` semantics of
  `_raisesContext`).
- `assertRecordValues` compares the reformatted rows cell by cell with
  `Cell = Value | Approx` (a `Value` cannot hold an `Approx`); the failure
  reports the reprs of both rows (Python: `pprint` + `difflib`). The
  `res.currency` comparison is async — `Approx` has no sync `PartialEq`, the
  comparisons go through `Approx::eq_value(...).await`.
- `assertItemsEqual` compares sorted `py_repr`s (unittest sorts the elements
  and compares).
- `assertTreesEqual` compares the element children only (the port's
  `element_children` does not yield comments/PIs, which lxml's iteration
  does); the attributes compare as sorted pairs (dict equality), text/tail as
  stripped strings.
- `_normalize_arch_for_assert` uses the XML parser for both `"xml"` and
  `"html"` (lxml's lenient `HTMLParser` has no equivalent dependency); an
  unknown parser method errors like the Python's `AttributeError`.
- `assertCanOpenTestCursor` raises `OdooError::internal` where the Python
  raises werkzeug's `BadRequest` (the error enum has no HTTP-400 variant; the
  http unit may replace it).
- `_logger.runbot(...)` logs at INFO (no runbot level in the `log` facade;
  the same decision as tests-core).
- `get_db_name` reads `config().db_name` plus the thread-local dbname
  (`set_thread_dbname`, set by the server threads — unit service-*); the
  multi-database `sys.exit` becomes `eprintln!` + `process::exit(1)`; an empty
  configuration panics like the Python `IndexError`.
- `test_xsd` passes the env placeholder (`Value::Null`) and `""` for the
  `None` url/path to `odoo_tools::xml_utils::_validate_xml` (that function is
  itself a `todo!()` of tools-a/odoo-orm; thread `ctx.env()` through when it
  takes a real environment).
- `TransactionCase.setUp`'s savepoint and the class-wide savepoint run on the
  runner-provided cursor; on a detached cursor the setup reports the closed
  cursor (the happy path is `#[ignore = "needs PostgreSQL"]`).
- `users` records each login's outcome under a scratch `OdooTestResult`
  merged back into the caller's (Python records through the one `_outcome`).

## Dependencies added
- none (only crates already listed in `crates/core/odoo-tests/Cargo.toml`).

## For the integrator
- **The `BaseCase` / `TransactionCase` contract for unit tests-http
  (`HttpCase(TransactionCase)`)**:
  - `common::BaseCase`: `pub struct BaseCase { pub case: case::TestCase, pub
    long_message: bool, pub warm: bool, pub http_request_key: String, pub
    http_request_allow_all: bool, pub profile_session: Option<String> }`.
    Build with `BaseCase::from_case(case::TestCase)` or
    `BaseCase::new(method_name, class_, registry, cr, env)`. `Deref` /
    `DerefMut` to `case::TestCase`, so the whole
    `TestContext`/assert surface is reachable.
  - `common::TransactionCase`: `pub struct TransactionCase { pub base:
    BaseCase }`, built with `TransactionCase::from_base(BaseCase)` or
    `TransactionCase::new(method_name, class_, registry, cr, env)`; `Deref` to
    `BaseCase`. **HttpCase should compose the same way** (`pub struct HttpCase
    { pub txn: TransactionCase }` + `Deref` to `TransactionCase`), which keeps
    `case.run(func, result)` and every assert reachable through the chain.
  - Body shape: `common::base_case::CaseBody<T> = for<'a> fn(&'a mut BaseCase)
    -> BoxFuture<'a, OdooResult<T>>`; the context managers take the generic
    `impl for<'a> FnOnce(&'a mut BaseCase) -> BoxFuture<'a, OdooResult<T>> +
    Send` bound (write HttpCase bodies as plain fns over `&mut BaseCase` —
    they pass through the deref chain and satisfy every manager here). For the
    entry `func` (`fn(&mut dyn TestContext)`), see tests-case's
    `as_test_fn` note — the same downcast applies, one level deep.
  - Overridable points: `set_up` / `set_up_class` are plain methods; a
    subclass calls its parent's first (`TransactionCase::set_up` chains
    `BaseCase::set_up`, which chains `case::TestCase::set_up`). The per-class
    hooks are registered with the exported macros
    `crate::register_transaction_case_hooks!(class_key)` /
    `crate::register_base_case_hooks!(class_key)` — for an `HttpCase`, write
    the same macro shape calling `HttpCase::set_up_class` (the macro needs the
    class key inlined; `fn` pointers cannot capture).
  - `TestEntry.is_http_case` remains the HttpCase marker (set by the entry
    builder — `isinstance(test, HttpCase)`); the tags helpers are
    `base_case::{default_test_tags, test_module_of}` (`__init_subclass__`).
- **`test_cursor::TestCursor::new` (tests-case's seam)**: the integrator
  inlines, around `TestCursor::new_unchecked(&cursor,
  common::registry_test_lock(), readonly,
  BaseCase::test_cursor_lock_timeout())`, the
  `current_test.assertCanOpenTestCursor()` gating (unit modules-loading
  needed for the check itself) and `common::flushing_cursor(cr, ...)` with its
  exit stored in `cnx.when_closed` — exactly as described in the tests-case
  status file. `BaseCase::new_test_cursor` is the `_patched_cursor` and shows
  the call shape.
- **Replace the remaining `todo!()` seams** as the units land: orm-search
  (`with_user`, `RecordCapturer`, `users`), orm-crud (`new_test_user`'s
  create; `warmup` runs once `env.flush_all` works), orm-core step 2
  (`set_uid`'s `default_env`, `flushing_cursor`'s transaction internals,
  `_wrote`), orm-registry (`Registry::new`/`cursor`/`get_sequences`/
  `signal_changes`; then decide the "cannot call Registry.new during testing"
  mechanism — e.g. a test-mode flag on the registry calling
  `BaseCase::forbidden_registry_new` — and the sequence-reset cleanups,
  which need interior mutability or a Transaction-side counter), odoo base
  crate (a query-recording hook for `assertQueries`; a `Callbacks` snapshot
  accessor for the setUp callback reset), modules-loading (the `current_test`
  checks in `flushing_cursor` / `release_test_lock` /
  `assertCanOpenTestCursor`), http-core (`debug_mode`'s `request_var`,
  `assertCanOpenTestCursor`'s cookie), orm-fields-1 (`Float.get_digits`
  `decimal.precision` names), base-ir-actions-report (`_run_wkhtmltopdf__`),
  base-res-users (`_crypt_context`), cli (`log_importing_test_framework`'s
  command), tools-a/orm (`_validate_xml`'s env).
- `TransactionCase.setUpClass` stores `cls.registry` / `cls.cr` in
  `base_case::{set_class_registry, set_class_cr}` (read by
  `registry_test_mode` when its arguments are `None`); the runner passes the
  same `Arc<Registry>` / cursor (per DB) to the instances — the instances do
  not read the class resources.
- `common::STANDALONE_TESTS` re-uses the `StandaloneTests` /
  `StandaloneFn` / `StandaloneScript` types of `test_module_operations.rs`
  (one registry, no new type) — `test_standalone` reads it as planned in the
  tests-case status file.
- `Transaction::clear()` in `_raises_context` calls the orm-core shim's
  `todo!()` body directly (it panics with the shim's message until orm-core
  step 2 lands).
- Tests: 122 passed, 2 ignored (`test_set_up_registers_the_savepoint...` needs
  PostgreSQL; `test_warmup_runs_the_body_twice` needs `env.flush_all`),
  4 seam-paths asserted with `#[should_panic(expected = "TODO(port)")]`.

## Integration pass (tests-integration)
- Filled from the lower crates that landed: `new_test_user` creates through
  the real `Records.create` (orm-crud), `RecordCapturer` snapshots through
  the real `Records.search(domain, order='id')` (orm-search), `users` runs
  the real `search_fetch(...)` (orm-search), `set_uid` sets
  `transaction.default_env` through the new `Transaction::set_default_env`
  (orm-core), `_field_digits` resolves `decimal.precision` names through
  `odoo_orm::fields_numeric::float_get_digits` (orm-fields).
- The `current_test` machinery: the `odoo.modules.module.current_test`
  global is the crate-local `CurrentTest` snapshot (`common/helpers.rs`);
  `flushing_cursor`'s isinstance gate, `_disable_flushing_cursor` branch
  and no-transaction branch run, the simulate-commit region
  (common.py:191-235) stays the `odoo_orm::test_support` seam;
  `release_test_lock` reports the current tag and exits on re-acquire
  failure; `assertCanOpenTestCursor` is complete (identity check + cookie
  check through `odoo_http::root::request_opt`); `with_user` searches
  through the ORM; `debug_mode` binds a real `Request` via
  `odoo_http::root::with_request` (the Mock of the Python — see the
  integration status file, Deviations); `_request_handler` is the real
  handler below the mock stack (raises `BlockedRequest`).
- `setUpClass` runs its tail (the psutil / mock-patcher sweeps are dropped,
  see Deviations) and `TransactionCase.set_up_class` stores the class env
  (`set_class_env` — read by the suite runner). The registration macros
  mark their classes as TransactionCase subclasses for the flushing_cursor
  isinstance gate.
- Remaining seams (unchanged, all outside this crate): `assertQueries`
  (query-recording hook on Cursor), `registry_test_mode` (odoo-orm
  test-cursor mode), the flushing_cursor simulate-commit region, freezegun
  (`FreezeTime`, `mock_datetime_and_now`), `allow_pdf_render`
  (`_run_wkhtmltopdf__` monkeypatch), `can_import` (compile-time),
  `get_method_additional_tags` (`inspect.getsource`), the `wrote` setter,
  the Cursor callback snapshot.
