# tests-core
- Crate: odoo-tests (`crates/core/odoo-tests`)
- Source: `odoo/tests/tag_selector.py`, `odoo/tests/result.py`, `odoo/tests/suite.py`, `odoo/tests/loader.py`
- Status: complete (loader/suite run-loop seams are `todo!()` for the other units — see "Not ported")

## Ported
- `tag_selector.rs`: `TagsSelector` complete (`new` with the bracket-aware
  splitter + `filter_spec_re` regex, `check` with the include/exclude/
  parameters cross-module logic); the truth-table tests of the `test_tests`
  addon (`test_tests_tags.py`: parser, split, selection, cross-module,
  parameters, negative-parameters) ported as `#[test]`s.
- `result.rs`: `Stat` (+ `__add__`), `real_time`, `ODOO_TEST_MAX_FAILED_TESTS`
  (LazyLock), `_TEST_ID` regex, `OdooTestResult` (counters, `startTest`/
  `stopTest`, `addError`/`addFailure`/`addSubTest`/`addSuccess`/`addSkip`,
  `wasSuccessful`, `update`, `log`, `log_stats` + `_stats_tree`, `py_repr`,
  `Display` (`__str__`), `_exc_info_to_string`, `logError`,
  `getErrorCallerInfo`, `_checkShouldStop`); the `soft_fail` and
  `collectStats` context managers as enter/exit method pairs.
- `suite.rs`: the crate-wide test contract (`TestEntry`, `TestFn`,
  `TestContext`, `Tags`, `Test`, `PreviousTestClass`, `ErrorHolder`) plus
  `OdooSuite`/`SuiteItem` (new/addTest/iter/len/countTestCases, `run`,
  `OdooSuite._handleClassSetUp` + `TestSuite._handleClassSetUp`,
  `OdooSuite._tearDownPreviousClass` + `TestSuite._tearDownPreviousClass`,
  `_createClassOrModuleLevelException`, `has_http_case`, `Display`).
- `loader.rs`: `make_suite` (+ `make_suite_from` with the config
  `test_tags` as a parameter, for testability), `run_suite`; the module
  documentation states the addon `tests()` convention.

## Not ported (todo!() in code)
- `suite.rs` `OdooSuite::run` (suite.py:48) — sets
  `odoo.modules.module.current_test = test` (unit modules-loading), and
  suite.py:52-83 — the class-setup check and the run/retry loop (`test(result)`,
  `_retry` flags, re-creating the test between retries) are TestCase
  machinery (unit tests-case).
- `suite.rs` `run` (suite.py:86) — sets `odoo.modules.module.current_test =
  None` (unit modules-loading).
- `suite.rs` `_handleClassSetUp_base` (suite.py:89-116) — `setUpClass()`,
  `_classSetupFailed`, `doClassCleanups`, `tearDown_exceptions` are TestCase
  class machinery (unit tests-case).
- `suite.rs` `_tearDownPreviousClass_base` (suite.py:130-156) —
  `tearDownClass()`/`doClassCleanups` class machinery (unit tests-case).
  (`_handleClassSetUp`/`_tearDownPreviousClass` wrappers above them ARE
  ported: the stats-collection condition and `result.collectStats`.)

## Dropped (no Rust equivalent needed)
- `tag_selector.py` — none (fully ported).
- `result.py` `_is_relevant_tb_level`, `_count_relevant_tb_levels` — Python
  traceback-frame walking; Rust has no traceback frames.
- `result.py` `__unittest = True` — marks frames invisible to Python
  tracebacks; meaningless in Rust.
- `result.py` `Stat.__add__`'s `other == 0` branch — defensive, nothing
  exercises it (`defaultdict(Stat)` never yields a bare `0`).
- `suite.py` `__unittest = True` — same as above.
- `suite.py` `BaseTestSuite`'s `addTests`, `debug`, `__repr__` — unused by
  the framework paths the port keeps (`Display` covers `__str__`).
- `loader.py` `get_test_modules`, `_get_tests_modules`,
  `_get_upgrade_test_modules`, `get_module_test_cases` — importlib/inspect
  discovery of `odoo.addons.<m>.tests` packages, replaced by the `tests()`
  convention (see "For the integrator"). `_get_upgrade_test_modules`
  (`odoo.upgrade.<m>`, `<m>.migrations`, `<m>.upgrades` file-based
  discovery) has no equivalent until migration crates exist.
- Task brief mentioned `unwrap_suite` / `make_flattened_test_suite` /
  `getModuleNamePath` — they do not exist in this Odoo 20 source tree
  (checked); nothing to port.

## Deviations from the Python behaviour
- The `Test` trait replaces unittest's duck-typed test objects
  (`TestCase`/`_SubTest`/`_ErrorHolder`): `id()`, `description()`,
  `logger_name()` per type; `result.getDescription` delegates to
  `test.description()`.
- `TagsSelector.check` takes `&mut TestEntry` and writes the selection state
  back on the entry (`test_params`, `test_modules`, `is_test_all`) exactly
  where Python writes `test._test_params` / `test._test_modules` /
  `test.is_test_all`. The `if not hasattr(test, 'test_tags')` early-return
  is dead here (every `TestEntry` has tags).
- `_test_params` signs are `char` (`'+'`/`'-'`) instead of `str`.
- `result._previousTestClass` holds `(module_path, class_name)` instead of
  the class object.
- `_exc_info_to_string` returns the exception line `"{type}: {message}"`
  (Python formats a full traceback); `getErrorCallerInfo` is always `None`;
  `log` routes through the `log` facade by target name, without
  `findCaller`/`makeRecord` positioning.
- `ODOO_TEST_MAX_FAILED_TESTS` is read once at first use (Python: at
  import); an unparseable env value falls back to `i64::MAX` instead of
  raising. `_check_should_stop_with(max)` factors the limit for tests.
  If a global report points back at the result itself, Python would recurse;
  the port would deadlock its mutex — nobody builds that cycle.
- The `soft_fail` / `collectStats` context managers are
  `*_enter()`/`*_exit()` method pairs (Rust has no context managers and the
  async-body closure form does not type-check with captured borrows); as in
  Python, a body that errors skips the recording.
- `_createClassOrModuleLevelException` reports every setup exception as an
  error: the port has no `SkipTest` error variant yet (unit tests-case owns
  the skip machinery) and `sys.exc_info()` tuples do not exist.
- `_logger.runbot(...)` (suite.py retry messages) has no level in the port's
  logging; the callers in the `todo!()` region will log at INFO.

## Dependencies added
- none (only crates already listed in `crates/core/odoo-tests/Cargo.toml`).

## For the integrator
- **The test contract this unit defines** (other units build on it):
  - `TestEntry` (`suite.rs`): one registered test — the stand-in for a
    TestCase instance bound to one `test_*` method. Fields: `class_name`,
    `name` (method), `module` (addon), `module_path` (`test.__module__`,
    e.g. `odoo.addons.sale.tests.test_sale_flow`), `tags` (`test_tags`),
    `sequence` (`test_sequence`), `cross_module` (`_cross_module`),
    `is_http_case` (`isinstance(test, HttpCase)`), `func`, plus the runtime
    selection state `test_params`/`test_modules`/`is_test_all` that
    `TagsSelector::check(&mut entry)` fills (Python writes these attributes
    on the test object).
  - `TestFn` / `TestContext` (`suite.rs`): `for<'a> fn(&'a mut dyn
    TestContext) -> BoxFuture<'a, OdooResult<()>>`; `TestContext` is a trait
    with `db_name()`, `registry() -> &odoo_orm::registry::Registry`,
    `cr() -> &odoo::sql_db::Cursor`, `env() ->
    &odoo_orm::environments::Environment`, `test_params()`,
    `test_modules()`. **Unit tests-case must implement `TestContext`** (and
    may extend it with its own accessors); test bodies are `TestFn`s.
  - `Test` trait (`suite.rs`): `id()`, `description()`, `logger_name()`,
    `is_failure_exception(&OdooError)` (default: `matches!(err,
    OdooError::ValidationError(_))` — the port's stand-in for
    `issubclass(err[0], test.failureException)`; tests-case should override
    it to match its assert machinery). Implemented here for `TestEntry` and
    `ErrorHolder`; **tests-case must implement it for its `_SubTest`**
    (description `"Subtest ..."`).
  - `OdooSuite` (`suite.rs`): `tests: Vec<SuiteItem>` (`Test(TestEntry)` |
    `Suite(OdooSuite)`), `new`/`addTest`/`iter`/`len`/`countTestCases`,
    `run(&self, &mut OdooTestResult)` (partly `todo!()`, see above),
    `has_http_case`. `ErrorHolder` stands for `_ErrorHolder`.
  - **Addon convention**: an addon crate exports its tests as
    `pub fn tests() -> Vec<TestEntry>` (like `AddonDef::models`);
    `loader.make_suite(module_names, addons: &[(String, Vec<TestEntry>)],
    position)` receives one pair per module. `make_suite` reads
    `config().test_tags` itself; `make_suite_from` takes it as a parameter.
  - `OdooTestResult` field names: `should_stop` (`shouldStop`),
    `tests_run` (`testsRun`), `soft_fail` (`_soft_fail`), `time_start`/
    `queries_start`, `previous_test_class` (`_previousTestClass`, as
    `(module_path, class_name)`), `module_set_up_failed`
    (`_moduleSetUpFailed`). The camelCase methods (`startTest`, `addError`,
    `addFailure`, `addSubTest`, `addSkip`, `addSuccess`, `wasSuccessful`,
    `printErrors`, `logError`, `log`, `log_stats`, `getDescription`) keep
    their Python names so the runner and the case machinery call them as the
    Python does; the context managers are `soft_fail_enter`/`soft_fail_exit`
    and `collect_stats_enter`/`collect_stats_exit`.
- Replace the `todo!()` call sites listed under "Not ported" once
  tests-case (TestCase class machinery, `_SubTest`) and modules-loading
  (`odoo.modules.module.current_test`) land.
- `_createClassOrModuleLevelException` needs the SkipTest representation of
  tests-case to distinguish skips from errors.

## Integration pass (tests-integration)
- The run loop of `OdooSuite::run` is complete: `_handleClassSetUp_base` /
  `_tearDownPreviousClass_base` delegate to `crate::case::handleClassSetUp`
  / `crate::case::tearDownPreviousClass`, `_createClassOrModuleLevelException`
  to `crate::case::create_class_or_module_level_exception`, and the
  suite.py:41-87 loop (retries, soft-fail + `lower_logging`, the class
  hooks, the skipped tests of a failed setUpClass) runs with unit tests
  pinning it — see `porting/status/tests-integration.md`.
- `odoo.modules.module.current_test` is the crate-local `CurrentTest`
  snapshot of `common/helpers.rs` (odoo-modules cannot reference the tests
  types — see the integration status file, Deviations).
- The `TestContext` trait gained `as_any` (the downcast hook); `case.rs`
  provides the `as_test_fn!` macro.
