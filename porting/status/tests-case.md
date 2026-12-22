# tests-case
- Crate: odoo-tests (`crates/core/odoo-tests`)
- Source: `odoo/tests/case.py`, `odoo/tests/test_cursor.py`, `odoo/tests/test_module_operations.py`, `odoo/tests/reports.py`, `odoo/tests/shell.py`
- Status: complete (the cross-unit seams are `todo!()` in `TestCursor::new`, `shell::run_tests` and `test_standalone` — see "Not ported" / "For the integrator")

## Ported
- `case.rs`: `TestCase` (implements `crate::suite::TestContext` **and**
  `crate::suite::Test`), `_Outcome` + `testPartExecutor`
  (`TestCase::test_part_executor`), `run` (setUp / test method / tearDown /
  `doCleanups` / `addSuccess` / `stopTest`, with the class-level skip
  check), `subTest` (`TestCase::sub_test`, body+result explicit — no context
  managers) and `_SubTest` (implements `Test`: `id()`
  `"{parent.id} [msg] (params)"`, `description()`, `logger_name()`,
  `runTest()`), `addCleanup`/`doCleanups`, `shortDescription`,
  `canonical_tag`/`_make_canonical_tag`/`_get_canonical_tags_params`/
  `get_canonical_tag`/`get_log_metadata`, the class-level state
  (`addClassCleanup`/`doClassCleanups`/`tearDown_exceptions`/
  `_classSetupFailed`/`__unittest_skip__` as a global table keyed by
  `PreviousTestClass`), the `SkipTest` representation
  (`skip_test`/`is_skip_test`/`skip_reason` — `Internal("SkipTest: …")`),
  the unittest assertion surface (`fail`, `skipTest`, `assertTrue/False`,
  `assertEqual/NotEqual` with the `_type_equality_funcs` registry and its
  five registrations of `__init__` + `assertDictEqual`/`assertListEqual`/
  `assertTupleEqual`/`assertSetEqual`/`assertMultiLineEqual` (free fns used
  as `EqualityFunc`s and methods), `assertIsNone/IsNotNone`,
  `assertIn/NotIn`, `assertAlmostEqual/NotAlmostEqual` (places/delta),
  `assertGreater/GreaterEqual/Less/LessEqual`, `addTypeEqualityFunc`,
  `assertRaises`/`assertRaisesRegex` as guards taking the test body, with
  the `ExpectedException` matcher type), plus the two suite seams:
  `handleClassSetUp`/`tearDownPreviousClass` (the full bodies of
  suite.py:89-116 / 130-156, with the `ClassHooks` registry for the
  per-class `setUpClass`/`tearDownClass`) and
  `create_class_or_module_level_exception` (with the `SkipTest` branch).
- `test_cursor.rs`: `TestCursor` (composition instead of subclassing — the
  `Cursor` methods `flush`/`commit`/`rollback`/`close` are re-implemented
  with the mocked connection in place of the real one), `MockedPsycoConnection`
  (`_check_savepoint`, `commit`, `rollback`, `reset`, `give_back` with the
  `_when_closed` hook, `closed`), `_cursors_stack` (a global
  `Vec<Arc<TestCursor>>` with `cursors_stack()`/`clear_cursors_stack()` and
  per-cursor ids standing for `id(self)`), `TestCursorLock` (the
  `threading.RLock` port: reentrant, manual release, `acquire_timeout`),
  `execute`, `now` (cached local time), `mark_closed` (the
  `common.check_cursor_stack` write), the state machine fully working on
  detached cursors in the unit tests.
- `test_module_operations.rs`: `BLACKLIST`/`IGNORE`/`INSTALL_BLACKLIST`,
  `install`/`uninstall`/`cycle` (dynamic `ir.module.module` calls),
  `addons_path` (via `odoo::config::options::check_addons_path`),
  `TestModuleOperationsArgs` (the argparse namespace),
  `test_cycle` (search → `valid_module` filter →
  `module.dependencies_id.depend_id.ids` graph → `topological_sort` →
  install/skip/cycle loop with `resume_at`), `valid_module` (the `valid`
  closure, factored for testability), `test_uninstall`,
  `StandaloneFn`/`StandaloneScript`/`StandaloneTests` (the
  `common.standalone_tests` registry types) and `_collect_scripts` (the
  `unique(func …)` of `test_standalone`, deduplicated by function),
  `test_standalone` (body complete behind the faketime seam).
- `reports.rs`: `try_report` (env-based signature; `_render` call, empty
  result error, pdf header check, `pdftotext` extraction
  (`_pdftotext` — std-only temp file), bad-expression scan
  (`_bad_expression_lines` + `_line_tail` for Python's `line[80:]`), html
  pass-through, unknown-format warning), `try_report_action` (the
  xml-id/int action resolution via `env.ref_`, the Gtk-client action loop
  (`_exec_action`: context update + `safe_eval` of the action context,
  act_window/submenu view emulation with `get_view`/`default_get`/the
  `(6, 0, ids)` wrap (`_wrap_one2many_value`), button extraction with
  weights (`_arch_buttons`, cancel skipping, `?N` names), button pressing
  (`rec.call(name)`), report actions → `try_report`, unknown type error),
  `Button`, `_arch_field_names` (`//field[not(ancestor::field)]` via
  `odoo_tools::xml_utils::xpath`).
- `shell.rs`: `run_tests` (full body behind the cli/server seams: workers
  check, `_init_modules` default, config `test_tags`/`test_enable` set and
  reset, `_run_tests`, `_log_test_report`), `_run_tests` +
  `_run_tests_from` (at_install then post_install suites, each skipped
  when empty, `report.update(run_suite(...))` with the report itself as
  global report), `_log_test_report`.

## Not ported (todo!() in code)
- `TestCursor::new` (test_cursor.py:43-76) — reads
  `odoo.modules.module.current_test` (unit modules-loading) for
  `assertCanOpenTestCursor` / `test_cursor_lock_timeout` (unit
  tests-common, `BaseCase.assertCanOpenTestCursor`, the class attribute
  `test_cursor_lock_timeout = 3600 if DISABLE_TIMEOUTS else 20`) and
  installs the exit of `common.flushing_cursor` (unit tests-common) into
  `cnx.when_closed`. The portable machinery is `TestCursor::new_unchecked`
  (lock acquisition, stack checks, closed flag) — the integrator inlines
  the two missing regions around it.
- `shell::run_tests` (shell.py:19-54) — shell.py:22 reads
  `odoo.cli.COMMAND` (unit cli) and shell.py:30-33 calls
  `service.server.server.http_spawn` (unit service-server). The rest of
  the body is complete (behind `#[allow(unreachable_code)]`, like
  `OdooSuite::run`).
- `test_standalone` (test_module_operations.py:182-209) —
  test_module_operations.py:184 calls `odoo.modules.db._check_faketime_mode`
  (unit modules-db). The rest of the body is complete.
- `parse_args` (test_module_operations.py:59-115) — argparse with
  subparsers, mutually exclusive fake commands and custom `Action`s; no
  argparse crate is a dependency of this crate. The namespace is
  `TestModuleOperationsArgs`; the `__main__` block (config mutations,
  `initialize_sys_path`, `init_logger`, the logging `dictConfig`, the
  `ODOO_PROFILE_PRELOAD` profiler) is server startup, owned by the `odoo`
  binary (unit cli).

## Dropped (no Rust equivalent needed)
- `case.py` `_complete_traceback` and `_Outcome`'s `exc_info`/traceback
  plumbing — Python traceback-frame walking; the port's
  `OdooTestResult._exc_info_to_string` formats the exception line only
  (tests-core decision). `__unittest = True` (frame markers) — same
  reason. `_callTestMethod(method)` — the port's runner passes the
  `TestFn` straight through; the indirection hook is that call itself.
  The `__init__` `ValueError` for a missing method name — methods are
  static `TestFn`s, not instance attributes.
- `case.py` `KeyboardInterrupt` re-raising in `testPartExecutor` — Python
  signal machinery.
- unittest stdlib surface not present in `case.py` and not needed by the
  framework: `assertLogs`/`assertWarns`, `assertSetEqual`'s set `Value`
  variant (`Value` has no set — the registered comparator compares sorted
  reprs), method-level `__unittest_skip__` flags (unittest decorators —
  the class-level flags are ported via `set_class_skip`; TestEntry carries
  no skip flag), the callable form of `assertRaises` (use the guard with
  the call as the body), `expectedFailure`, `type-equality` for
  `set`/`frozenset` never matching.
- The assert methods the task brief listed that do **not exist in the
  Odoo 20 tree** (checked `odoo/tests/`): `assertRaisesUserError`,
  `assertRaisesAccessError`, `assertRaisesValidationError`,
  `assertQueryCountEqual`. `assertQueryCount`/`assertQueries`/
  `assertRecordValues`/`assertRaises`/`assertRaisesRegex`/`assertXMLEqual`
  /… are `common.py` `BaseCase` members → unit tests-common, like in the
  Python tree (`common.py:790-1057`).
- `test_cursor.py` — `MockedPsycoConnection.__getattr__` (delegate to the
  raw connection): callers use `cnx.cursor` directly. `self._cnx._obj =
  self._obj` and `Savepoint(obj)`: the raw-connection plumbing the Python
  uses to keep the savepoint queries out of the query counts — the port
  creates the savepoint through `Cursor::savepoint(false)` on the wrapped
  cursor, so those queries **are counted by `sql_counter`** (deviation,
  see below). `self._cnx._cursor.sql_log_count += self.sql_log_count`
  (`_close`): the port has one global `sql_counter`, nothing to propagate.
- `shell.py` — `TEST_MODULE_NAME_PATTERN` + `_clear_loaded_test_modules`
  (`sys.modules` eviction so modified test modules re-import): the port
  links its tests statically, there is no import machinery. The psycopg2
  `STATUS_READY` mid-transaction check + rollback before testing: no
  equivalent on the port's `Cursor`. `Registry._lock` and the
  `registry.loaded`/`registry.ready` toggling: the port keeps registries
  in `Registry::get_or_new` (own lock) behind a shared `Arc`.
  `config['test_enable'] = None`/`config['test_tags'] = None` reset to the
  port defaults (`false`/empty) — both falsy like Python's `None`.
- `test_module_operations.py` — the `__main__` block (see "Not ported"),
  `_check_faketime_mode` (unit modules-db, seam).

## Deviations from the Python behaviour
- **`TestCase` implements both `TestContext` and `Test`** (tests-core's
  contracts): `TestContext` is implemented directly on the struct
  (`db_name` from `registry.db_name`, `registry`, `cr` (the case keeps its
  own cursor — a detached *environment* has none), `env`, `test_params`,
  `test_modules`); `Test` provides `id()` `"{module}.{class}.{method}"`,
  `description()` `"Class.method"` (the port's shape, matching
  `TestEntry::description` — Python renders `"method (Class)"`),
  `logger_name()` `module_path`, default `is_failure_exception`.
- **SkipTest** is `OdooError::Internal("SkipTest: <reason>")` (the error
  enum has no skip variant); `is_skip_test`/`skip_reason` are the
  `isinstance`/`str(e)` of the Python. `_createClassOrModuleLevelException`
  (in this unit) handles the skip branch; tests-core's suite method still
  reports everything as an error (see "For the integrator").
- **failureException = AssertionError** is `OdooError::ValidationError`
  (tests-core's default matcher); the assert helpers raise it; `fail(msg)`
  returns it.
- **Context managers become explicit bodies**: `with self.subTest(...)` is
  `case.sub_test(msg, params, &mut result, body)` (the Python reads the
  result through `self._outcome`; the Rust closure shape cannot, so the
  result is an argument); `with self.assertRaises(cls):` is
  `case.assertRaises(matcher, body).await` returning the caught error
  (the `cm.exception`).
- `_type_equality_funcs` stores comparator fn pointers keyed by the
  `Value` variant name (`"dict"`, `"list"`, `"tuple"`, `"str"`; Python's
  `set`/`frozenset` registrations are kept but `Value` has no set
  variant). `assertEqual` dispatches on `type(first)` like Python. The
  comparators fail with simplified messages (`repr != repr` — no
  line-by-line diffs).
- `py_round` (`assertAlmostEqual`) rounds half away from zero; Python
  rounds half to even — only exact-boundary differences differ.
- The class-level state (`_class_cleanups`, `tearDown_exceptions`,
  `_classSetupFailed`, `__unittest_skip__`) lives in a global table keyed
  by `(module_path, class_name)` (`PreviousTestClass`) because Python keys
  it on the class object. Per-class `setUpClass`/`tearDownClass` come from
  the `ClassHooks` registry (`register_class_hooks`) — the base TestCase's
  are no-ops when a class registered nothing.
- `TestCursor` **composes** the `Cursor` instead of subclassing it (the
  Rust `Cursor` is a final handle): `cnx.cursor` is the wrapped real
  cursor, and the inherited `Cursor.flush/commit/rollback/close` bodies
  are re-implemented on it with the mocked connection substituted — the
  same statements, hooks and loops as `odoo::sql_db`. The test cursor owns
  its own `precommit/postcommit/prerollback/postrollback` callbacks, cache
  and transaction hooks, like every Python `Cursor` instance.
- `TestCursor::now()` returns `datetime.now()` (`chrono::Local::now()
  .naive_local()`) cached in `_now`, reset by commit/rollback — no DB
  query, like the Python override.
- The savepoint/`SET TRANSACTION READ ONLY` statements go through
  `Cursor::execute_raw` and are counted by the global `sql_counter`
  (Python hides them behind the raw connection object) — a small
  over-count in `assertQueryCount`-style measurements around test cursors.
- `TestCursorLock.release()` on a lock the thread does not hold logs an
  error instead of raising `RuntimeError`.
- `_run_tests` passes the running report as the global report of both
  `run_suite` calls (Python does the same); the port wraps it in
  `Arc<Mutex<>>`.
- `reports.rs` — `try_report`/`try_report_action` take the `Environment`
  instead of `(cr, uid, context)` (the port's `api.Environment(cr, uid,
  ctx)` needs the registry; the caller builds it). The `wiz_data` /
  `wiz_buttons` closure variables of `try_report_action` are parameters of
  `_exec_action`. A `Ret::Records` result of a pressed button becomes
  `Value::Bool(true)` — the action loop only reads the result's dict-ness
  (`isinstance(result, dict)`) and a recordset is not a dict. The Python
  `assert`s inside `try_report_action` ("Could not read action…", "Cannot
  use the view without a model", "Did not return any arch…", "view form
  doesn't have any buttons to press!") become `ValidationError` errors —
  in the Python they raise `AssertionError`, i.e. the test *failure*
  exception, which is `ValidationError` here. Other `ValueError`/`KeyError`
  paths become `Internal` errors per the porting guide. `_pdftotext` names
  its temp file from the process id and the current time (`tempfile` is
  not a dependency of this crate).
- `test_module_operations.rs` — `StandaloneTests` carries `(name, func)`
  pairs (Python logs `func.__name__`); `_collect_scripts` deduplicates by
  the function like Python's `unique(func …)`. `_module_id` errors with
  `MissingError` on a `NewId` (`int(NewId)` raises in Python).
- `shell.rs` — `run_tests` takes the addon `tests()` exports (Python
  discovers them by importing `odoo.addons.<m>.tests`); `_run_tests_from`
  takes the config `test_tags` explicitly (same idea as tests-core's
  `make_suite_from`).

## Dependencies added
- none (only crates already listed in `crates/core/odoo-tests/Cargo.toml`).

## For the integrator
- **The `TestCase` contract** (this unit's deliverable for tests-common and
  the suite):
  - `case::TestCase` implements `suite::TestContext` and `suite::Test`.
    Build one with `TestCase::new(method_name, Some((module_path,
    class_name)), registry, cr, env)` or `TestCase::from_entry(&entry,
    …)`. `registry`/`cr`/`env` are what `BaseCase` expects its subclasses
    to initialize; the runner passes the entry's `func` to
    `case.run(func, &mut result)`.
  - **Bodies that need the assert surface**: `TestEntry.func` is a
    `fn(&mut dyn TestContext)`, which cannot call the `TestCase` methods.
    The ported test classes should write their bodies as
    `case::SubTestFn` (`fn(&mut TestCase) -> BoxFuture<OdooResult<()>>`)
    and register them wrapped. To make that safe, **add to the
    `TestContext` trait (tests-core)**:
    `fn as_any(&mut self) -> &mut dyn std::any::Any;` and provide in
    `case.rs`:
    ```rust
    pub fn as_test_fn(func: SubTestFn) -> crate::suite::TestFn {
        |ctx| Box::pin(async move {
            let case = ctx.as_any().downcast_mut::<TestCase>()
                .expect("the runner stores a TestCase");
            func(case).await
        })
    }
    ```
    (not added now: it needs the trait change). The suite runner must
    store a `TestCase` per entry and call `entry.func(&mut case)` for this
    to hold.
  - **Suite seams**: replace the `todo!()` bodies of
    `OdooSuite::_handleClassSetUp_base` and `_tearDownPreviousClass_base`
    with `crate::case::handleClassSetUp(test, result).await` and
    `crate::case::tearDownPreviousClass(test, result).await` (full ported
    bodies of suite.py:89-116/130-156, including the
    `currentClass == previousClass` and `_moduleSetUpFailed` checks), and
    make `OdooSuite::_createClassOrModuleLevelException` delegate to
    `crate::case::create_class_or_module_level_exception` (adds the
    `case::is_skip_test` branch tests-core had to leave out). The
    class-setup/teardown hooks of the ported `common.py` classes
    (`TransactionCase.setUpClass`, …) must be registered with
    `case::register_class_hooks((module_path, class_name), ClassHooks {
    setUpClass, tearDownClass })`; unregistered classes get the no-op base
    behaviour, and `case::set_class_skip` /
    `case::set_class_setup_failed` /
    `case::doClassCleanups` / `case::addClassCleanup` /
    `case::take_class_tear_down_exceptions` are the other class-state
    accessors the suite loop (`OdooSuite::run`, suite.py:52-83) needs
    (`test.__class__._classSetupFailed` and the per-test instance
    recreation between retries stay in the suite — the retry loop needs
    `TestEntry` cloning plus `test._test_params`/`_test_modules`, which
    live on the entry).
  - **test_cursor → tests-common**: `common.rs` calls
    `TestCursor::new(&cursor, lock, readonly)` (currently the `todo!()`
    seam). When filling it: run the `current_test.assertCanOpenTestCursor()`
    gating **before** `TestCursor::new_unchecked(&cursor, lock.clone(),
    readonly, Duration::from_secs(timeout))` — `timeout` is
    `BaseCase.test_cursor_lock_timeout` (3600 if `DISABLE_TIMEOUTS` else
    20) — then enter `flushing_cursor(cursor)` and store its exit in
    `test_cursor.cnx.when_closed` (`Box<dyn Fn() -> BoxFuture<'static,
    OdooResult<()>> + Send>`) before the unchecked constructor's tail runs
    (it sets `_closed = false` and pushes the stack). `common` also needs:
    `TestCursorLock::new()` for `_registry_test_lock`
    (`acquire_timeout`/`release`/`count`), `TestCursor::cursors_stack()` +
    `mark_closed()` + `TestCursor::clear_cursors_stack()` for
    `check_cursor_stack` (common.py:1373-1379), and `MockedPsycoConnection
    ::set_session` is a no-op like the Python.
  - **shell.rs**: replace the `todo!()` in `run_tests` with the
    `odoo.cli.COMMAND != "shell"` check (unit cli) and the
    `server.httpd`/`server.http_spawn()` call (unit service-server); the
    body below is complete. `run_tests`/`_run_tests` need the addon
    `tests()` exports as `&[(String, Vec<TestEntry>)]`.
  - **test_module_operations.rs**: `test_standalone`'s `todo!()` is the
    `odoo.modules.db._check_faketime_mode` call (unit modules-db); its
    `StandaloneTests` registry type should be reconciled with whatever
    tests-common defines for `common.standalone_tests` (one of the two
    should re-export the other). `parse_args` needs an argparse story (no
    crate is listed); `Registry::get_or_new` needs unit orm-registry's
    `Registry::new` to land before any of the module-operations functions
    can run.
  - `case.rs` does **not** port the `common.BaseCase` assertions
    (`assertQueryCount`, `assertQueries`, `assertRecordValues`,
    `assertXMLEqual`, …) — they are unit tests-common's (common.py:790+).
    The names `assertRaisesUserError`, `assertRaisesAccessError`,
    `assertRaisesValidationError`, `assertQueryCountEqual` do not exist
    in the Odoo 20 tree (checked); nothing to port there.

## Integration pass (tests-integration)
- The suite seams are wired: `OdooSuite::run` calls the full
  `handleClassSetUp` / `tearDownPreviousClass` /
  `create_class_or_module_level_exception` of this unit, and the runner
  stores a `TestCase` per entry (`from_entry` now inherits the entry's
  selection state). The runner's case construction, the retry loop and
  the `current_test` global are in `porting/status/tests-integration.md`.
- `TestContext` gained `as_any` and `case.rs` ships the `as_test_fn!`
  macro (a `TestFn` is a plain fn pointer, so the wrapping body path is
  inlined into a non-capturing closure) plus `TestCase::id` (the
  `id(self)` stand-in the `current_test is not self` check compares).
- `TestCursor::new` runs the `current_test` gating (the assert, the cookie
  check and `test_cursor_lock_timeout` through the crate-local snapshot)
  around `new_unchecked(..., current)`; the flushing enter of its tail is
  complete for the disabled/no-transaction branches, and its
  simulate-commit branch stays the `odoo_orm::test_support` seam.
- `shell.rs` runs the `odoo.cli.COMMAND != 'shell'` check through
  `odoo_service::cli_command::COMMAND`; only the `http_spawn` seam
  remains (no global handle on the running threaded server).
