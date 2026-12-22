//! Port of `odoo/tests/case.py` (unit: tests-case).
//!
//! Python vendors `unittest.TestCase` as `case.TestCase`; the port carries the
//! same machinery on the [`TestCase`] struct:
//!
//! - the run loop ([`TestCase::run`], `_Outcome`/`testPartExecutor`),
//! - `subTest` / `_SubTest` ([`TestCase::sub_test`], [`_SubTest`]),
//! - `addCleanup` / `doCleanups` and the class-level twins
//!   (`addClassCleanup` / `doClassCleanups`, keyed by
//!   [`crate::suite::PreviousTestClass`] — Python keeps them on the class
//!   object),
//! - the class-level state the suite reads (`_classSetupFailed`,
//!   `__unittest_skip__`, the `setUpClass`/`tearDownClass` hooks),
//! - the canonical tags and the log metadata,
//! - the unittest assertion surface the base class provides (`fail`,
//!   `skipTest`, `assertEqual` and friends, `assertRaises` as a guard taking
//!   the test body). The Odoo-specific assertions of `common.BaseCase`
//!   (`assertQueryCount`, `assertQueries`, `assertRecordValues`, ...) belong
//!   to unit tests-common, like in the Python tree.
//!
//! What has no Rust equivalent is listed in the status file (`_complete_traceback`
//! and the `__unittest` frame markers are Python traceback machinery).

// The unittest API keeps its camelCase names (`assertRaises`, `doCleanups`,
// `_callSetUp`, ...): the test framework calls them exactly like the Python
// does (see result.rs for the same convention).
#![allow(non_snake_case)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use regex::Regex;

use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo::value::py_float_repr;
use odoo_orm::environments::Environment;
use odoo_orm::registry::Registry;

use crate::result::OdooTestResult;
use crate::suite::{BoxFuture, ErrorHolder, PreviousTestClass, Test, TestContext, TestEntry};

/// The class identity Python keys its class-level state on (`type(test)`),
/// as `(module_path, class_name)` like `result.previous_test_class`.
pub type ClassKey = PreviousTestClass;

/// `_subtest_msg_sentinel = object()` — the default `msg` of `subTest`. The
/// port represents it with `Option::None`.
///
/// `unittest.SkipTest`: the port's error type (`OdooError`) has no skip
/// variant, so a skip is an `Internal` error carrying a `"SkipTest: "` prefix
/// (see the status file, Deviations).
const SKIP_TEST_PREFIX: &str = "SkipTest: ";

/// `raise SkipTest(reason)`
pub fn skip_test(reason: impl Into<String>) -> OdooError {
    OdooError::internal(format!("{SKIP_TEST_PREFIX}{}", reason.into()))
}

/// `isinstance(exception, case.SkipTest)`
pub fn is_skip_test(err: &OdooError) -> bool {
    matches!(err, OdooError::Internal(msg) if msg.starts_with(SKIP_TEST_PREFIX))
}

/// `str(exception)` when it is a `SkipTest`.
pub fn skip_reason(err: &OdooError) -> String {
    match err {
        OdooError::Internal(msg) => msg
            .strip_prefix(SKIP_TEST_PREFIX)
            .unwrap_or(msg)
            .to_string(),
        other => other.to_string(),
    }
}

/// `_Outcome(test, result)`: holder for the outcome of the parts of a test
/// run. The Python holds the test and the result; the port's executor
/// (`TestCase::test_part_executor`) receives them, so only the `success`
/// flag is kept.
#[derive(Debug, Clone, Copy, Default)]
pub struct _Outcome {
    /// `self.success`
    pub success: bool,
}

impl _Outcome {
    /// `_Outcome(test, result)` — starts successful.
    pub fn new() -> _Outcome {
        _Outcome { success: true }
    }
}

/// `_formatMessage(msg, standardMsg)`: the message an assert fails with.
pub fn _format_message(standard_msg: &str, msg: &str) -> String {
    if msg.is_empty() {
        standard_msg.to_string()
    } else {
        format!("{standard_msg} : {msg}")
    }
}

/// The type key `_type_equality_funcs` is keyed on (`type(first)`): the
/// `Value` variant name for the types the Python registers (`set` and
/// `frozenset` have no `Value` variant and never match).
fn value_type_key(value: &Value) -> &'static str {
    match value {
        Value::Object(_) => "dict",
        Value::Array(_) => "list",
        Value::Tuple(_) => "tuple",
        Value::Str(_) => "str",
        _ => "",
    }
}

/// An entry of `_type_equality_funcs`: the Python stores the method *name*
/// (`'assertDictEqual'`) and calls it with `(first, second, msg)`; it fails
/// with a message (the `failureException` argument).
pub type EqualityFunc = fn(&Value, &Value, &str) -> Result<(), String>;

/// `unittest assertDictEqual`: same keys, same values.
pub fn assertDictEqual(first: &Value, second: &Value, msg: &str) -> Result<(), String> {
    let standard = format!("{} != {}", first.py_repr(), second.py_repr());
    let (Some(first), Some(second)) = (first.as_object(), second.as_object()) else {
        return Err(_format_message(&standard, msg));
    };
    if first.len() != second.len()
        || !first
            .iter()
            .all(|(key, value)| second.get(key).is_some_and(|other| value.py_eq(other)))
    {
        return Err(_format_message(&standard, msg));
    }
    Ok(())
}

/// `unittest assertListEqual`: same length, same items in the same order.
pub fn assertListEqual(first: &Value, second: &Value, msg: &str) -> Result<(), String> {
    let standard = format!("{} != {}", first.py_repr(), second.py_repr());
    let (Some(first), Some(second)) = (first.as_slice(), second.as_slice()) else {
        return Err(_format_message(&standard, msg));
    };
    if first.len() != second.len() || !first.iter().zip(second).all(|(a, b)| a.py_eq(b)) {
        return Err(_format_message(&standard, msg));
    }
    Ok(())
}

/// `unittest assertTupleEqual`: the list comparison, on tuples.
pub fn assertTupleEqual(first: &Value, second: &Value, msg: &str) -> Result<(), String> {
    assertListEqual(first, second, msg)
}

/// `unittest assertSetEqual`: same elements, whatever the order. (The port
/// compares sorted reprs; `Value` has no set variant.)
pub fn assertSetEqual(first: &Value, second: &Value, msg: &str) -> Result<(), String> {
    let standard = format!("{} != {}", first.py_repr(), second.py_repr());
    let (Some(first), Some(second)) = (first.as_slice(), second.as_slice()) else {
        return Err(_format_message(&standard, msg));
    };
    let mut first: Vec<String> = first.iter().map(|v| v.py_repr()).collect();
    let mut second: Vec<String> = second.iter().map(|v| v.py_repr()).collect();
    first.sort();
    second.sort();
    if first != second {
        return Err(_format_message(&standard, msg));
    }
    Ok(())
}

/// `unittest assertMultiLineEqual`: two strings must be equal (the Python
/// renders a line-by-line diff; the port reports the reprs, see the status
/// file).
pub fn assertMultiLineEqual(first: &Value, second: &Value, msg: &str) -> Result<(), String> {
    let standard = format!("{} != {}", first.py_repr(), second.py_repr());
    if first.py_eq(second) {
        return Ok(());
    }
    Err(_format_message(&standard, msg))
}

/// `_type_equality_funcs` as registered by `TestCase.__init__`.
pub fn default_type_equality_funcs() -> Vec<(&'static str, EqualityFunc)> {
    vec![
        ("dict", assertDictEqual),
        ("list", assertListEqual),
        ("tuple", assertTupleEqual),
        ("set", assertSetEqual),
        ("frozenset", assertSetEqual),
        ("str", assertMultiLineEqual),
    ]
}

/// The `expected_exception` argument of `assertRaises`/`assertRaisesRegex`:
/// Python exception classes have no Rust equivalent, so the port represents
/// them by their `issubclass` check (a matcher over [`OdooError`]) plus the
/// class name for the messages.
#[derive(Clone, Copy)]
pub struct ExpectedException {
    matches: fn(&OdooError) -> bool,
    name: &'static str,
}

impl ExpectedException {
    /// A custom matcher (the tuple form `assertRaises((A, B))` and any
    /// specific class the port has no constructor for).
    pub const fn new(matches: fn(&OdooError) -> bool, name: &'static str) -> ExpectedException {
        ExpectedException { matches, name }
    }

    /// `odoo.exceptions.UserError`
    pub fn user_error() -> ExpectedException {
        ExpectedException::new(|e| matches!(e, OdooError::UserError(_)), "UserError")
    }

    /// `odoo.exceptions.ValidationError`
    pub fn validation_error() -> ExpectedException {
        ExpectedException::new(|e| matches!(e, OdooError::ValidationError(_)), "ValidationError")
    }

    /// `odoo.exceptions.AccessError`
    pub fn access_error() -> ExpectedException {
        ExpectedException::new(|e| matches!(e, OdooError::AccessError(_)), "AccessError")
    }

    /// `odoo.exceptions.AccessDenied`
    pub fn access_denied() -> ExpectedException {
        ExpectedException::new(|e| matches!(e, OdooError::AccessDenied(_)), "AccessDenied")
    }

    /// `odoo.exceptions.MissingError`
    pub fn missing_error() -> ExpectedException {
        ExpectedException::new(|e| matches!(e, OdooError::MissingError(_)), "MissingError")
    }

    /// `except UserError` — the whole family (`OdooError::is_user_error`).
    pub fn user_error_family() -> ExpectedException {
        ExpectedException::new(OdooError::is_user_error, "UserError")
    }

    /// Any error (the port's stand-in for catching `Exception`).
    pub fn any_error() -> ExpectedException {
        ExpectedException::new(|_| true, "Exception")
    }

    /// `issubclass(exc, expected_exception)`
    pub fn matches(&self, err: &OdooError) -> bool {
        (self.matches)(err)
    }
}

impl std::fmt::Display for ExpectedException {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name)
    }
}

/// The body of a `subTest` block (the `with self.subTest(): body` of the
/// Python), the same shape as [`crate::suite::TestFn`] on [`TestCase`].
pub type SubTestFn = for<'a> fn(&'a mut TestCase) -> BoxFuture<'a, OdooResult<()>>;

/// One cleanup of `addCleanup`: an async function receiving the test case
/// (the Python bakes `function(*args, **kwargs)` into a closure). `Sync` is
/// required so that a `TestCase` (which owns cleanups) can be a `Test`.
pub type CleanupFn = Box<
    dyn for<'a> FnOnce(&'a mut TestCase) -> BoxFuture<'a, OdooResult<()>> + Send + Sync,
>;

/// One cleanup of `addClassCleanup`: an async function without a receiver
/// (a classmethod's `function(*args, **kwargs)`).
pub type ClassCleanupFn = Box<dyn FnOnce() -> BoxFuture<'static, OdooResult<()>> + Send>;

/// The class-level methods of a ported TestCase class (`cls.setUpClass` /
/// `cls.tearDownClass` are defined by the subclasses in Python —
/// `common.py`, unit tests-common). Unit tests-common registers the ported
/// classes here with [`register_class_hooks`], keyed by
/// [`PreviousTestClass`] like `result.previous_test_class`.
#[derive(Clone, Copy)]
pub struct ClassHooks {
    /// `cls.setUpClass` (a classmethod borrows nothing: `'static`)
    pub setUpClass: fn() -> BoxFuture<'static, OdooResult<()>>,
    /// `cls.tearDownClass`
    pub tearDownClass: fn() -> BoxFuture<'static, OdooResult<()>>,
}

/// The class-level state Python keeps on the class object:
/// `_class_cleanups`, `tearDown_exceptions`, `_classSetupFailed` and
/// `__unittest_skip__` / `__unittest_skip_why__`.
#[derive(Default)]
struct ClassState {
    cleanups: Vec<ClassCleanupFn>,
    tear_down_exceptions: Vec<OdooError>,
    setup_failed: bool,
    skip_why: Option<String>,
}

static CLASS_STATE: LazyLock<Mutex<HashMap<ClassKey, ClassState>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

static CLASS_HOOKS: LazyLock<Mutex<HashMap<ClassKey, ClassHooks>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn with_class_state<T>(class: ClassKey, f: impl FnOnce(&mut ClassState) -> T) -> T {
    let mut states = CLASS_STATE.lock().unwrap_or_else(|p| p.into_inner());
    let state = states.entry(class).or_default();
    f(state)
}

/// `TestCase.addClassCleanup(function, *args, **kwargs)`: same as
/// `addCleanup`, except the cleanup items are called even if setUpClass
/// fails (unlike tearDownClass). The class is explicit in the port (Python
/// binds `cls`).
pub fn addClassCleanup(
    class: ClassKey,
    function: impl FnOnce() -> BoxFuture<'static, OdooResult<()>> + Send + 'static,
) {
    with_class_state(class, |state| state.cleanups.push(Box::new(function)));
}

/// `TestCase.doClassCleanups`: execute all class cleanup functions, collecting
/// the errors in the class's `tearDown_exceptions`.
pub async fn doClassCleanups(class: ClassKey) {
    with_class_state(class, |state| state.tear_down_exceptions.clear());
    loop {
        let cleanup = with_class_state(class, |state| state.cleanups.pop());
        let Some(cleanup) = cleanup else {
            break;
        };
        if let Err(err) = cleanup().await {
            with_class_state(class, |state| state.tear_down_exceptions.push(err));
        }
    }
}

/// `cls.tearDown_exceptions`, consumed by the suite (`suite.py:112` and
/// `suite.py:150`).
pub fn take_class_tear_down_exceptions(class: ClassKey) -> Vec<OdooError> {
    with_class_state(class, |state| std::mem::take(&mut state.tear_down_exceptions))
}

/// `cls._classSetupFailed`
pub fn class_setup_failed(class: ClassKey) -> bool {
    with_class_state(class, |state| state.setup_failed)
}

/// `cls._classSetupFailed = ...`
pub fn set_class_setup_failed(class: ClassKey, failed: bool) {
    with_class_state(class, |state| state.setup_failed = failed);
}

/// `cls.__unittest_skip__` / `cls.__unittest_skip_why__` combined: `Some`
/// reason when the class is skipped. (The decorators that set them are
/// unittest machinery; the ported classes register themselves with
/// [`set_class_skip`].)
pub fn class_skip_reason(class: ClassKey) -> Option<String> {
    with_class_state(class, |state| state.skip_why.clone())
}

/// `cls.__unittest_skip__ = ...` / `cls.__unittest_skip_why__ = ...`
pub fn set_class_skip(class: ClassKey, skip_why: Option<String>) {
    with_class_state(class, |state| state.skip_why = skip_why);
}

/// Register the `setUpClass`/`tearDownClass` of a ported TestCase class
/// (Python resolves them on the class object; see [`ClassHooks`]).
pub fn register_class_hooks(class: ClassKey, hooks: ClassHooks) {
    CLASS_HOOKS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(class, hooks);
}

fn class_hooks(class: ClassKey) -> Option<ClassHooks> {
    CLASS_HOOKS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&class)
        .copied()
}

/// `_SubTest(test_case, message, params)`: a test case representing a
/// `subTest` block (a `Test` the results are recorded under).
#[derive(Debug, Clone)]
pub struct _SubTest {
    /// `self._message` (`None` when the Python default sentinel is kept).
    pub message: Option<String>,
    /// `self.params`
    pub params: Object,
    /// `self.test_case.id()` (the Python holds the parent case; the port
    /// snapshots the strings it reads).
    parent_id: String,
    /// `str(self.test_case)`
    parent_str: String,
    /// `self.test_case.__module__` (`Test::logger_name`)
    parent_logger: String,
}

impl _SubTest {
    /// `_SubTest(test_case, message, params)`
    pub fn new(test_case: &TestCase, message: Option<String>, params: Object) -> _SubTest {
        _SubTest {
            message,
            params,
            parent_id: test_case.id(),
            parent_str: test_case.description(),
            parent_logger: test_case.logger_name(),
        }
    }

    /// `runTest()`: subtests cannot be run directly.
    pub fn runTest(&self) -> OdooError {
        OdooError::internal("subtests cannot be run directly")
    }

    /// `_subDescription()`: `" [msg] (k=...) ..."`, or `(<subtest>)`.
    fn _subDescription(&self) -> String {
        let mut parts = Vec::new();
        if let Some(message) = &self.message {
            parts.push(format!("[{message}]"));
        }
        if !self.params.is_empty() {
            let params_desc = self
                .params
                .iter()
                .map(|(k, v)| format!("{k}={}", v.py_repr()))
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!("({params_desc})"));
        }
        if parts.is_empty() {
            "(<subtest>)".to_string()
        } else {
            parts.join(" ")
        }
    }
}

impl Test for _SubTest {
    /// `id()`: `"{test_case.id()} {subDescription}"`.
    fn id(&self) -> String {
        format!("{} {}", self.parent_id, self._subDescription())
    }

    /// `__str__`: `"{test_case} {subDescription}"`.
    fn description(&self) -> String {
        format!("{} {}", self.parent_str, self._subDescription())
    }

    /// `__module__`, inherited from the parent test case's class.
    fn logger_name(&self) -> String {
        self.parent_logger.clone()
    }
}

/// The `test_case` argument of `_Outcome.testPartExecutor`: the object the
/// error is reported against. The Python distinguishes `_SubTest` with an
/// `isinstance` in `TestCase._addError`; the port carries the distinction
/// explicitly.
enum ExecutedPart {
    /// setUp / test method / tearDown / cleanups of the test case itself.
    Case,
    /// a `subTest` block: reported through `result.addSubTest`.
    SubTest(Arc<_SubTest>),
}

impl ExecutedPart {
    /// the `Test` the skip is reported against (`result.addSkip(test_case, ..)`).
    fn skip_test(&self) -> Option<&dyn Test> {
        match self {
            ExecutedPart::Case => None,
            ExecutedPart::SubTest(subtest) => Some(subtest.as_ref()),
        }
    }
}

/// `case.TestCase`: the port's stand-in for a TestCase instance. The
/// `registry` / `cr` / `env` attributes the Python expects the subclasses to
/// initialize (`common.BaseCase`) are constructor arguments here, and the
/// test method is the [`crate::suite::TestFn`] the runner passes to
/// [`TestCase::run`].
pub struct TestCase {
    /// `self._testMethodName`
    pub test_method_name: &'static str,
    /// `type(self)` as `(module_path, class_name)`; `None` for instances
    /// built without a class (the port needs the class for the class-level
    /// flags and the canonical tag).
    pub class_: Option<ClassKey>,
    /// The instance identity (`id(self)`), standing for the object identity
    /// the `current_test is not self` check of `assertCanOpenTestCursor`
    /// compares (common.py:1147) and the retry re-creation of the suite
    /// (suite.py:75 — a new instance, a new id). Assigned by the constructor.
    pub id: u64,
    /// `self._outcome`
    outcome: Option<_Outcome>,
    /// `self._cleanups`
    cleanups: Vec<CleanupFn>,
    /// `self._subtest`
    subtest: Option<Arc<_SubTest>>,
    /// `self._type_equality_funcs`: the detailed comparators per value type.
    type_equality_funcs: Vec<(&'static str, EqualityFunc)>,
    /// `self.registry` (BaseCase expects the subclass to initialize it).
    pub registry: Arc<Registry>,
    /// `self.cr`
    pub cr: Cursor,
    /// `self.env`
    pub env: Environment,
    /// `self._test_params`, filled by `TagsSelector::check`
    pub test_params: Vec<(char, String)>,
    /// `self._test_modules`, filled by `TagsSelector::check`
    pub test_modules: Vec<String>,
}

/// The `id(self)` counter of the test cases.
static TEST_IDS: LazyLock<AtomicU64> = LazyLock::new(|| AtomicU64::new(1));

/// The next test-case identity (`id(self)` of a newly built instance).
pub fn next_test_id() -> u64 {
    TEST_IDS.fetch_add(1, Ordering::SeqCst)
}

impl TestCase {
    /// `TestCase.__init__(methodName='runTest')`: create an instance of the
    /// class that will use the named test method when executed. (The Python
    /// raises `ValueError` when the instance has no method with that name;
    /// the port's methods are static `TestFn`s and cannot be checked here.)
    pub fn new(
        method_name: &'static str,
        class_: Option<ClassKey>,
        registry: Arc<Registry>,
        cr: Cursor,
        env: Environment,
    ) -> TestCase {
        TestCase {
            test_method_name: method_name,
            class_,
            id: next_test_id(),
            outcome: None,
            cleanups: Vec::new(),
            subtest: None,
            type_equality_funcs: default_type_equality_funcs(),
            registry,
            cr,
            env,
            test_params: Vec::new(),
            test_modules: Vec::new(),
        }
    }

    /// The instance a suite runner builds for a [`TestEntry`] (Python:
    /// `test.__class__(test._testMethodName)`). The selection state
    /// (`_test_params`/`_test_modules`) Python writes on the instance lives
    /// on the entry in the port (`TagsSelector::check` writes it back there),
    /// so the fresh instance inherits it — including between retries, where
    /// the Python copies `old_test._test_params` onto the re-created test
    /// (suite.py:76-77).
    pub fn from_entry(
        entry: &TestEntry,
        registry: Arc<Registry>,
        cr: Cursor,
        env: Environment,
    ) -> TestCase {
        let mut case = TestCase::new(
            entry.name,
            Some((entry.module_path, entry.class_name)),
            registry,
            cr,
            env,
        );
        case.test_params = entry.test_params.clone();
        case.test_modules = entry.test_modules.clone();
        case
    }

    /// `self.__class__.__name__`.
    pub fn class_name(&self) -> &str {
        self.class_.map(|c| c.1).unwrap_or("")
    }

    /// `self.__module__`.
    pub fn module_path(&self) -> &str {
        self.class_.map(|c| c.0).unwrap_or("")
    }

    /// `addCleanup(function, *args, **kwargs)`: add a function, with
    /// arguments, to be called when the test is completed. Functions added
    /// are called on a LIFO basis and are called after tearDown on test
    /// failure or success. Cleanup items are called even if setUp fails
    /// (unlike tearDown).
    pub fn addCleanup(
        &mut self,
        function: impl for<'a> FnOnce(&'a mut TestCase) -> BoxFuture<'a, OdooResult<()>> + Send + Sync + 'static,
    ) {
        self.cleanups.push(Box::new(function));
    }

    /// `shortDescription()`: always None (the port keeps no docstring
    /// lookup).
    pub fn shortDescription(&self) -> Option<String> {
        None
    }

    /// The `success` flag of the current `_Outcome` (all parts passed so far).
    fn outcome_success(&self) -> bool {
        self.outcome.as_ref().map(|o| o.success).unwrap_or(true)
    }

    /// `TestCase._addError(result, test, exc_info)`: report one error. The
    /// Python distinguishes `_SubTest` with an `isinstance`; the port takes
    /// the [`ExecutedPart`]. (`failureException` is `AssertionError` in
    /// Python; the port's assert helpers raise `ValidationError` errors,
    /// which count as failures.)
    fn _add_error(&self, result: &mut OdooTestResult, part: &ExecutedPart, err: &OdooError) {
        match part {
            ExecutedPart::Case => {
                if matches!(err, OdooError::ValidationError(_)) {
                    result.addFailure(self, err);
                } else {
                    result.addError(self, err);
                }
            }
            ExecutedPart::SubTest(subtest) => {
                result.addSubTest(self, subtest.as_ref(), Some(err));
            }
        }
    }

    /// `with outcome.testPartExecutor(test_case, isTest): body` — run `body`
    /// and classify its outcome (case.py:26-46): a `SkipTest` is reported
    /// with `result.addSkip`, any other error through `TestCase._addError`.
    /// (`KeyboardInterrupt` re-raising is Python signal machinery, and the
    /// traceback completion of `_complete_traceback` has no Rust equivalent.)
    async fn test_part_executor(
        &mut self,
        result: &mut OdooTestResult,
        part: ExecutedPart,
        body: impl for<'a> FnOnce(&'a mut TestCase) -> BoxFuture<'a, OdooResult<()>>,
    ) {
        if let Err(err) = body(&mut *self).await {
            if let Some(outcome) = self.outcome.as_mut() {
                outcome.success = false;
            }
            if is_skip_test(&err) {
                let reported: &dyn Test = part.skip_test().unwrap_or(self);
                result.addSkip(reported, skip_reason(&err).as_str());
            } else {
                self._add_error(result, &part, &err);
            }
        }
    }

    /// `TestCase.setUp` (the unittest base): a no-op. The Python subclasses
    /// (`common.py`, unit tests-common) override it; a ported test class
    /// chains its own setup the same way.
    pub async fn set_up(&mut self) -> OdooResult<()> {
        Ok(())
    }

    /// `TestCase.tearDown` (the unittest base): a no-op.
    pub async fn tear_down(&mut self) -> OdooResult<()> {
        Ok(())
    }

    /// `_callSetUp()`
    pub async fn _callSetUp(&mut self) -> OdooResult<()> {
        self.set_up().await
    }

    /// `_callTearDown()`
    pub async fn _callTearDown(&mut self) -> OdooResult<()> {
        self.tear_down().await
    }

    /// `TestCase.run(result)`: run the test method between setUp and
    /// tearDown, every part guarded by the outcome executor. The test method
    /// is the [`crate::suite::TestFn`] of the entry being run (Python:
    /// `getattr(self, self._testMethodName)`; the `_callTestMethod` indirection
    /// hook is that very call here).
    pub async fn run(
        &mut self,
        method: crate::suite::TestFn,
        result: &mut OdooTestResult,
    ) -> OdooResult<()> {
        result.startTest(self);

        // `skip = self.__class__.__unittest_skip__ or testMethod.__unittest_skip__`
        // — the method-level flags have no representation in the port (they
        // come from unittest decorators; see the status file).
        let skip_why = self.class_.and_then(class_skip_reason);
        if let Some(skip_why) = skip_why {
            result.addSkip(self, skip_why.as_str());
            result.stopTest(self);
            return Ok(());
        }

        self.outcome = Some(_Outcome::new());
        self.test_part_executor(result, ExecutedPart::Case, |case| -> BoxFuture<'_, OdooResult<()>> {
            Box::pin(case._callSetUp())
        })
        .await;
        if self.outcome_success() {
            self.test_part_executor(result, ExecutedPart::Case, move |case| method(case))
                .await;
            self.test_part_executor(result, ExecutedPart::Case, |case| -> BoxFuture<'_, OdooResult<()>> {
                Box::pin(case._callTearDown())
            })
            .await;
        }
        self.doCleanups(result).await;
        if self.outcome_success() {
            result.addSuccess(self);
        }
        // finally: stopTest, and clear the outcome (no more needed)
        result.stopTest(self);
        self.outcome = None;
        Ok(())
    }

    /// `TestCase.doCleanups`: execute all cleanup functions (LIFO), reporting
    /// their errors like the other parts.
    pub async fn doCleanups(&mut self, result: &mut OdooTestResult) {
        while let Some(cleanup) = self.cleanups.pop() {
            self.test_part_executor(result, ExecutedPart::Case, move |case| cleanup(case))
                .await;
        }
    }

    /// `TestCase.subTest(msg, **params)` used as a context manager
    /// (`with self.subTest(msg, **params): body`): run `body` in a subtest
    /// identified by the optional message and keyword parameters. A failure
    /// in the subtest marks the test case as failed but resumes execution,
    /// allowing further test code to be executed. (Rust has no context
    /// managers; the body and the result are explicit arguments — see the
    /// status file.)
    pub async fn sub_test(
        &mut self,
        msg: Option<String>,
        params: Object,
        result: &mut OdooTestResult,
        body: impl for<'a> FnOnce(&'a mut TestCase) -> BoxFuture<'a, OdooResult<()>>,
    ) {
        let parent = self.subtest.clone();
        let mut merged = params;
        if let Some(parent) = &parent {
            // `params = {**params, **{k: v for k, v in parent.params.items() if k not in params}}`
            let inherited: Vec<(String, Value)> = parent
                .params
                .iter()
                .filter(|(k, _)| !merged.contains_key(k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            for (k, v) in inherited {
                merged.insert(k, v);
            }
        }
        let subtest = Arc::new(_SubTest::new(self, msg, merged));
        self.subtest = Some(subtest.clone());
        // `with self._outcome.testPartExecutor(self._subtest, isTest=True): yield`
        self.test_part_executor(result, ExecutedPart::SubTest(subtest), body)
            .await;
        // finally: self._subtest = parent
        self.subtest = parent;
    }

    // ------------------------------------------------------------------
    // Canonical tags and log metadata
    // ------------------------------------------------------------------

    /// `TestCase.canonical_tag`
    pub fn canonical_tag(&self) -> String {
        self.get_canonical_tag(None)
    }

    /// `_make_canonical_tag(tag='', module=None, test_class=None, test_method=None, params=None)`
    pub fn _make_canonical_tag(
        tag: &str,
        module: Option<&str>,
        test_class: Option<&str>,
        test_method: Option<&str>,
        params: Option<&str>,
    ) -> String {
        let mut tag = tag.to_string();
        if let Some(module) = module {
            tag = format!("{tag}/{module}");
        }
        if let Some(test_class) = test_class {
            tag = format!("{tag}:{test_class}");
        }
        if let Some(test_method) = test_method {
            tag = format!("{tag}.{test_method}");
        }
        if let Some(params) = params {
            tag = format!("{tag}[{params}]");
        }
        tag
    }

    /// `_get_canonical_tags_params(log=None)`: `(module, test_class, test_method, params)`.
    fn _get_canonical_tags_params(
        &self,
        _log: Option<&str>,
    ) -> (String, String, String, Option<String>) {
        let mut module = self.module_path().to_string();
        for prefix in ["odoo.addons.", "odoo.upgrade."] {
            if let Some(stripped) = module.strip_prefix(prefix) {
                module = stripped.to_string();
            }
        }
        let module = format!("{}.py", module.replace('.', "/"));
        (module, self.class_name().to_string(), self.test_method_name.to_string(), None)
    }

    /// `get_canonical_tag(log=None)`
    pub fn get_canonical_tag(&self, log: Option<&str>) -> String {
        let (module, test_class, test_method, params) = self._get_canonical_tags_params(log);
        Self::_make_canonical_tag(
            "",
            Some(&module),
            Some(&test_class),
            Some(&test_method),
            params.as_deref(),
        )
    }

    /// The canonical tag of a test identified by its module/class/method —
    /// the `_get_canonical_tags_params` + `_make_canonical_tag` pair without
    /// an instance (the `CurrentTest` snapshot of `common/helpers.rs` builds
    /// its tag with it, before the running instance exists).
    pub fn canonical_tag_of(module_path: &str, class_name: &str, method: &str) -> String {
        let mut module = module_path.to_string();
        for prefix in ["odoo.addons.", "odoo.upgrade."] {
            if let Some(stripped) = module.strip_prefix(prefix) {
                module = stripped.to_string();
            }
        }
        let module = format!("{}.py", module.replace('.', "/"));
        Self::_make_canonical_tag("", Some(&module), Some(class_name), Some(method), None)
    }

    /// `get_log_metadata(_log)`
    pub fn get_log_metadata(&self, log: Option<&str>) -> Object {
        let mut metadata = Object::new();
        metadata.insert("canonical_tag".to_string(), Value::from(self.get_canonical_tag(log)));
        metadata
    }

    // ------------------------------------------------------------------
    // The unittest assertion surface
    // ------------------------------------------------------------------

    /// `TestCase.fail(msg)`: the `failureException` of the port
    /// (`AssertionError` in Python → `ValidationError` here).
    pub fn fail(&self, msg: impl Into<String>) -> OdooError {
        OdooError::validation(msg.into())
    }

    /// `TestCase.skipTest(reason)`
    #[allow(non_snake_case)]
    pub fn skipTest(&self, reason: impl Into<String>) -> OdooError {
        skip_test(reason)
    }

    /// `assertTrue(expr, msg=None)`
    pub fn assertTrue(&self, expr: bool, msg: &str) -> OdooResult<()> {
        if !expr {
            return Err(self.fail(_format_message("False is not true", msg)));
        }
        Ok(())
    }

    /// `assertFalse(expr, msg=None)`
    pub fn assertFalse(&self, expr: bool, msg: &str) -> OdooResult<()> {
        if expr {
            return Err(self.fail(_format_message("True is not false", msg)));
        }
        Ok(())
    }

    /// `assertEqual(first, second, msg=None)`: dispatches to the registered
    /// equality func of `first`'s type, falling back to plain equality.
    pub fn assertEqual(&self, first: &Value, second: &Value, msg: &str) -> OdooResult<()> {
        let key = value_type_key(first);
        if !key.is_empty() {
            if let Some((_, func)) = self.type_equality_funcs.iter().find(|(k, _)| *k == key) {
                return func(first, second, msg).map_err(OdooError::validation);
            }
        }
        if !first.py_eq(second) {
            return Err(self.fail(_format_message(
                &format!("{} != {}", first.py_repr(), second.py_repr()),
                msg,
            )));
        }
        Ok(())
    }

    /// `assertNotEqual(first, second, msg=None)`
    pub fn assertNotEqual(&self, first: &Value, second: &Value, msg: &str) -> OdooResult<()> {
        if first.py_eq(second) {
            return Err(self.fail(_format_message(
                &format!("{} == {}", first.py_repr(), second.py_repr()),
                msg,
            )));
        }
        Ok(())
    }

    /// `assertIsNone(obj, msg=None)`
    pub fn assertIsNone(&self, obj: &Value, msg: &str) -> OdooResult<()> {
        if !obj.is_null() {
            return Err(self.fail(_format_message(
                &format!("{} is not None", obj.py_repr()),
                msg,
            )));
        }
        Ok(())
    }

    /// `assertIsNotNone(obj, msg=None)`
    pub fn assertIsNotNone(&self, obj: &Value, msg: &str) -> OdooResult<()> {
        if obj.is_null() {
            return Err(self.fail(_format_message("unexpectedly None", msg)));
        }
        Ok(())
    }

    /// `assertIn(member, container, msg=None)`
    pub fn assertIn(&self, member: &Value, container: &Value, msg: &str) -> OdooResult<()> {
        let contained = contains(member, container);
        if !contained {
            return Err(self.fail(_format_message(
                &format!("{} not found in {}", member.py_repr(), container.py_repr()),
                msg,
            )));
        }
        Ok(())
    }

    /// `assertNotIn(member, container, msg=None)`
    pub fn assertNotIn(&self, member: &Value, container: &Value, msg: &str) -> OdooResult<()> {
        let contained = contains(member, container);
        if contained {
            return Err(self.fail(_format_message(
                &format!("{} found in {}", member.py_repr(), container.py_repr()),
                msg,
            )));
        }
        Ok(())
    }

    /// `assertAlmostEqual(first, second, places=7, msg=None, delta=None)`:
    /// test that `first` and `second` are approximately equal by comparing
    /// the difference between them to the number of decimal `places`, or to
    /// an absolute `delta`.
    pub fn assertAlmostEqual(
        &self,
        first: f64,
        second: f64,
        places: i32,
        msg: &str,
        delta: Option<f64>,
    ) -> OdooResult<()> {
        if let Some(delta) = delta {
            if (first - second).abs() <= delta {
                return Ok(());
            }
            return Err(self.fail(_format_message(
                &format!(
                    "{} != {} within {} delta",
                    py_float_repr(first),
                    py_float_repr(second),
                    py_float_repr(delta)
                ),
                msg,
            )));
        }
        let diff = second - first;
        if py_round(diff, places) == 0.0 {
            return Ok(());
        }
        Err(self.fail(_format_message(
            &format!(
                "{} != {} within {} places",
                py_float_repr(first),
                py_float_repr(second),
                places
            ),
            msg,
        )))
    }

    /// `assertNotAlmostEqual(first, second, places=7, msg=None, delta=None)`
    pub fn assertNotAlmostEqual(
        &self,
        first: f64,
        second: f64,
        places: i32,
        msg: &str,
        delta: Option<f64>,
    ) -> OdooResult<()> {
        if let Some(delta) = delta {
            if (first - second).abs() > delta {
                return Ok(());
            }
            return Err(self.fail(_format_message(
                &format!(
                    "{} == {} within {} delta",
                    py_float_repr(first),
                    py_float_repr(second),
                    py_float_repr(delta)
                ),
                msg,
            )));
        }
        let diff = second - first;
        if py_round(diff, places) != 0.0 {
            return Ok(());
        }
        Err(self.fail(_format_message(
            &format!(
                "{} == {} within {} places",
                py_float_repr(first),
                py_float_repr(second),
                places
            ),
            msg,
        )))
    }

    /// `assertGreater(first, second, msg=None)`
    pub fn assertGreater(&self, first: &Value, second: &Value, msg: &str) -> OdooResult<()> {
        match first.py_cmp(second) {
            Some(std::cmp::Ordering::Greater) => Ok(()),
            _ => Err(self.fail(_format_message(
                &format!("{} not greater than {}", first.py_repr(), second.py_repr()),
                msg,
            ))),
        }
    }

    /// `assertGreaterEqual(first, second, msg=None)`
    pub fn assertGreaterEqual(&self, first: &Value, second: &Value, msg: &str) -> OdooResult<()> {
        match first.py_cmp(second) {
            Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal) => Ok(()),
            _ => Err(self.fail(_format_message(
                &format!("{} not greater than or equal to {}", first.py_repr(), second.py_repr()),
                msg,
            ))),
        }
    }

    /// `assertLess(first, second, msg=None)`
    pub fn assertLess(&self, first: &Value, second: &Value, msg: &str) -> OdooResult<()> {
        match first.py_cmp(second) {
            Some(std::cmp::Ordering::Less) => Ok(()),
            _ => Err(self.fail(_format_message(
                &format!("{} not less than {}", first.py_repr(), second.py_repr()),
                msg,
            ))),
        }
    }

    /// `assertLessEqual(first, second, msg=None)`
    pub fn assertLessEqual(&self, first: &Value, second: &Value, msg: &str) -> OdooResult<()> {
        match first.py_cmp(second) {
            Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal) => Ok(()),
            _ => Err(self.fail(_format_message(
                &format!("{} not less than or equal to {}", first.py_repr(), second.py_repr()),
                msg,
            ))),
        }
    }

    /// `addTypeEqualityFunc(typeobj, func)`: register a custom equality
    /// function for the given type (`'dict'`, `'list'`, `'tuple'`, `'set'`,
    /// `'frozenset'`, `'str'` — see [`value_type_key`]).
    pub fn addTypeEqualityFunc(&mut self, type_: &'static str, func: EqualityFunc) {
        if let Some(entry) = self.type_equality_funcs.iter_mut().find(|(k, _)| *k == type_) {
            entry.1 = func;
        } else {
            self.type_equality_funcs.push((type_, func));
        }
    }

    /// `with self.assertRaises(expected_exception): body` — the context
    /// manager form as a guard: run `body`, require the expected exception,
    /// and return it (the `cm.exception` of the Python). A wrong exception is
    /// re-raised, no exception fails the assert. (The Python callable form
    /// `assertRaises(cls, callable, *args)` is the same guard with the call
    /// as the body.)
    pub async fn assertRaises(
        &mut self,
        expected_exception: ExpectedException,
        body: impl for<'a> FnOnce(&'a mut TestCase) -> BoxFuture<'a, OdooResult<()>>,
    ) -> OdooResult<OdooError> {
        match body(&mut *self).await {
            Err(err) if expected_exception.matches(&err) => Ok(err),
            Err(err) => Err(err),
            Ok(()) => Err(self.fail(format!("{expected_exception} not raised"))),
        }
    }

    /// `with self.assertRaisesRegex(expected_exception, expected_regex): body`
    pub async fn assertRaisesRegex(
        &mut self,
        expected_exception: ExpectedException,
        expected_regex: &str,
        body: impl for<'a> FnOnce(&'a mut TestCase) -> BoxFuture<'a, OdooResult<()>>,
    ) -> OdooResult<OdooError> {
        let err = self.assertRaises(expected_exception, body).await?;
        let regex = Regex::new(expected_regex)
            .map_err(|e| OdooError::internal(format!("bad expected_regex: {e}")))?;
        if !regex.is_match(&err.to_string()) {
            return Err(self.fail("Regex did not match"));
        }
        Ok(err)
    }

    /// `assertDictEqual(d1, d2, msg=None)`
    #[allow(non_snake_case)]
    pub fn assertDictEqual(&self, d1: &Value, d2: &Value, msg: &str) -> OdooResult<()> {
        assertDictEqual(d1, d2, msg).map_err(|m| self.fail(m))
    }

    /// `assertListEqual(list1, list2, msg=None)`
    #[allow(non_snake_case)]
    pub fn assertListEqual(&self, list1: &Value, list2: &Value, msg: &str) -> OdooResult<()> {
        assertListEqual(list1, list2, msg).map_err(|m| self.fail(m))
    }

    /// `assertTupleEqual(tuple1, tuple2, msg=None)`
    #[allow(non_snake_case)]
    pub fn assertTupleEqual(&self, tuple1: &Value, tuple2: &Value, msg: &str) -> OdooResult<()> {
        assertTupleEqual(tuple1, tuple2, msg).map_err(|m| self.fail(m))
    }

    /// `assertSetEqual(set1, set2, msg=None)`
    #[allow(non_snake_case)]
    pub fn assertSetEqual(&self, set1: &Value, set2: &Value, msg: &str) -> OdooResult<()> {
        assertSetEqual(set1, set2, msg).map_err(|m| self.fail(m))
    }

    /// `assertMultiLineEqual(first, second, msg=None)`
    #[allow(non_snake_case)]
    pub fn assertMultiLineEqual(&self, first: &Value, second: &Value, msg: &str) -> OdooResult<()> {
        assertMultiLineEqual(first, second, msg).map_err(|m| self.fail(m))
    }
}

/// `member in container` for the `assertIn` family: membership in a
/// list/tuple, substring in a string, key in a dict.
fn contains(member: &Value, container: &Value) -> bool {
    match container {
        Value::Array(items) | Value::Tuple(items) => items.iter().any(|item| item.py_eq(member)),
        Value::Str(s) => member.as_str().map(|m| s.contains(m)).unwrap_or(false),
        Value::Object(o) => member.as_str().map(|m| o.contains_key(m)).unwrap_or(false),
        _ => false,
    }
}

/// Python's `round(value, places)` for the `assertAlmostEqual` check. (The
/// port rounds half away from zero where Python rounds half to even; only
/// exact-boundary differences are affected — see the status file.)
fn py_round(value: f64, places: i32) -> f64 {
    let factor = 10f64.powi(places);
    (value * factor).round() / factor
}

impl Test for TestCase {
    /// `TestCase.id()`: `"%s.%s.%s" % (__module__, class, method)`.
    fn id(&self) -> String {
        format!("{}.{}.{}", self.module_path(), self.class_name(), self.test_method_name)
    }

    /// `str(test_case)` in the port's shape (`"Class.method"`, like
    /// `TestEntry::description` — Python renders `"method (Class)"`).
    fn description(&self) -> String {
        format!("{}.{}", self.class_name(), self.test_method_name)
    }

    /// `test.__module__`
    fn logger_name(&self) -> String {
        self.module_path().to_string()
    }
}

impl TestContext for TestCase {
    /// `self.registry.db_name`
    fn db_name(&self) -> &str {
        self.registry.db_name.as_str()
    }

    /// The downcast hook the test bodies use (`TestCase::as_test_fn`): a
    /// `TestFn` receives `&mut dyn TestContext` and cannot call the assert
    /// surface without recovering the concrete `TestCase`.
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn registry(&self) -> &Registry {
        &self.registry
    }

    /// `self.env.cr`
    fn cr(&self) -> &Cursor {
        &self.cr
    }

    fn env(&self) -> &Environment {
        &self.env
    }

    fn test_params(&self) -> &[(char, String)] {
        &self.test_params
    }

    fn test_modules(&self) -> &[String] {
        &self.test_modules
    }
}

/// Wrap a `SubTestFn` (a body over `&mut TestCase`) as a `TestFn` (the
/// `TestEntry.func` shape, over `&mut dyn TestContext`): the runner stores a
/// `TestCase` per entry, so the downcast recovers it (see the status file,
/// "For the integrator" of tests-case, which prescribed this helper).
///
/// A `TestFn` is a plain `fn` pointer and a capturing closure cannot coerce
/// to one, so this is a macro: the body expression is inlined into a
/// non-capturing closure (pass a function path, like
/// `as_test_fn!(my_module::test_body)` — not a local variable).
#[macro_export]
macro_rules! as_test_fn {
    ($func:path) => {
        |ctx| {
            Box::pin(async move {
                let case = ctx
                    .as_any()
                    .downcast_mut::<$crate::case::TestCase>()
                    .expect("the runner stores a TestCase");
                ($func)(case).await
            })
        }
    };
}

/// `suite._createClassOrModuleLevelException` (suite.py:118): report an
/// exception raised by setUpClass/tearDownClass as an error of an
/// [`ErrorHolder`] named `'{method_name} ({parent})'` — with the
/// `case.SkipTest` branch of the Python (tests-core's port of the suite
/// method reports every exception as an error; the skip machinery lives in
/// this unit). `sys.exc_info()` tuples do not exist in the port: `info` is
/// the exception itself.
pub fn create_class_or_module_level_exception(
    result: &mut OdooTestResult,
    exception: &OdooError,
    method_name: &str,
    parent: &str,
    info: Option<&OdooError>,
) {
    let error_name = format!("{method_name} ({parent})");
    let error = ErrorHolder::new(error_name);
    if is_skip_test(exception) {
        result.addSkip(&error, skip_reason(exception).as_str());
    } else {
        result.addError(&error, info.unwrap_or(exception));
    }
}

/// `TestSuite._handleClassSetUp` (suite.py:89-116): the class-setup step the
/// suite's `_handleClassSetUp_base` (unit tests-core, a `todo!()`) delegates
/// to — reset `_classSetupFailed`, run the class's `setUpClass` (from the
/// [`ClassHooks`] registry; the base TestCase's is a no-op), and on failure
/// report the exception and run `doClassCleanups`.
#[allow(non_snake_case)]
pub async fn handleClassSetUp(test: &TestEntry, result: &mut OdooTestResult) -> OdooResult<()> {
    let current_class: ClassKey = (test.module_path, test.class_name);
    // `if currentClass == previousClass: return`
    if result.previous_test_class == Some(current_class) {
        return Ok(());
    }
    // `if result._moduleSetUpFailed: return`
    if result.module_set_up_failed {
        return Ok(());
    }
    // `if currentClass.__unittest_skip__: return`
    if class_skip_reason(current_class).is_some() {
        return Ok(());
    }

    set_class_setup_failed(current_class, false);
    let class_name = format!("{}.{}", test.module_path, test.class_name);
    let outcome = match class_hooks(current_class) {
        Some(hooks) => (hooks.setUpClass)().await,
        None => Ok(()), // the no-op setUpClass of the base TestCase
    };
    if let Err(exception) = outcome {
        set_class_setup_failed(current_class, true);
        create_class_or_module_level_exception(result, &exception, "setUpClass", &class_name, None);
    }
    // finally:
    if class_setup_failed(current_class) {
        doClassCleanups(current_class).await;
        for exception in take_class_tear_down_exceptions(current_class) {
            create_class_or_module_level_exception(
                result,
                &exception,
                "setUpClass",
                &class_name,
                Some(&exception),
            );
        }
    }
    Ok(())
}

/// `TestSuite._tearDownPreviousClass` (suite.py:130-156): the class-teardown
/// step the suite's `_tearDownPreviousClass_base` (unit tests-core, a
/// `todo!()`) delegates to — run the previous class's `tearDownClass` (from
/// the [`ClassHooks`] registry) and its `doClassCleanups`, reporting the
/// errors on `_ErrorHolder`s.
#[allow(non_snake_case)]
pub async fn tearDownPreviousClass(
    test: Option<&TestEntry>,
    result: &mut OdooTestResult,
) -> OdooResult<()> {
    let current_class: Option<ClassKey> = test.map(|t| (t.module_path, t.class_name));
    // `if currentClass == previousClass: return` (`type(None)` never equals a
    // test class)
    if current_class.is_some() && current_class == result.previous_test_class {
        return Ok(());
    }
    // `if not previousClass: return`
    let Some(previous_class) = result.previous_test_class else {
        return Ok(());
    };
    // `if previousClass._classSetupFailed: return`
    if class_setup_failed(previous_class) {
        return Ok(());
    }
    // `if previousClass.__unittest_skip__: return`
    if class_skip_reason(previous_class).is_some() {
        return Ok(());
    }
    let class_name = format!("{}.{}", previous_class.0, previous_class.1);
    let outcome = match class_hooks(previous_class) {
        Some(hooks) => (hooks.tearDownClass)().await,
        None => Ok(()),
    };
    if let Err(exception) = outcome {
        create_class_or_module_level_exception(result, &exception, "tearDownClass", &class_name, None);
    }
    // finally:
    doClassCleanups(previous_class).await;
    for exception in take_class_tear_down_exceptions(previous_class) {
        create_class_or_module_level_exception(
            result,
            &exception,
            "tearDownClass",
            &class_name,
            Some(&exception),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    use crate::suite::TestEntry;

    /// A registry without models and a detached environment over it — the
    /// no-database environment the ORM shim provides for exactly this. The
    /// cursor is a bare detached one (a detached *environment* carries no
    /// cursor; the TestCase keeps its own).
    fn test_case(method: &'static str) -> TestCase {
        let registry = Arc::new(Registry::init("test_db", Vec::new()));
        let env = Environment::detached(registry.clone());
        let cr = Cursor::detached("test_db");
        TestCase::new(
            method,
            Some(("odoo.addons.test_tests.tests.test_case", "TestCase")),
            registry,
            cr,
            env,
        )
    }

    fn entry() -> TestEntry {
        entry_named("TestCase")
    }

    fn entry_named(class_name: &'static str) -> TestEntry {
        let func: crate::suite::TestFn = |_ctx| Box::pin(async { Ok(()) });
        TestEntry::new(
            class_name,
            "test_something",
            "test_tests",
            "odoo.addons.test_tests.tests.test_case",
            vec!["standard".to_string(), "post_install".to_string()],
            func,
        )
    }

    fn assert_error() -> OdooError {
        OdooError::validation("assertEqual: 1 != 2")
    }

    #[test]
    fn test_skip_helpers() {
        let skip = skip_test("not today");
        assert!(is_skip_test(&skip));
        assert!(!is_skip_test(&assert_error()));
        assert_eq!(skip_reason(&skip), "not today");
    }

    #[test]
    fn test_format_message() {
        assert_eq!(_format_message("standard", ""), "standard");
        assert_eq!(_format_message("standard", "extra"), "standard : extra");
    }

    #[test]
    fn test_assert_equal_and_inequality() {
        let case = test_case("test_x");
        case.assertEqual(&v!(1), &v!(1), "").unwrap();
        // loose numeric equality like Python (`True == 1`)
        case.assertEqual(&v!(true), &v!(1), "").unwrap();
        let err = case.assertEqual(&v!(1), &v!(2), "wrong").unwrap_err();
        assert_eq!(err.to_string(), "1 != 2 : wrong");
        // the str comparator is used for two strings
        let err = case.assertEqual(&v!("a"), &v!("b"), "").unwrap_err();
        assert_eq!(err.to_string(), "'a' != 'b'");

        case.assertNotEqual(&v!(1), &v!(2), "").unwrap();
        assert!(case.assertNotEqual(&v!(1), &v!(1), "").is_err());

        case.assertTrue(2 > 1, "").unwrap();
        assert!(case.assertTrue(false, "nope").is_err());
        case.assertFalse(false, "").unwrap();
        assert!(case.assertFalse(true, "").is_err());
    }

    #[test]
    fn test_assert_none_and_membership() {
        let case = test_case("test_x");
        case.assertIsNone(&null, "").unwrap();
        let err = case.assertIsNone(&v!(3), "still there").unwrap_err();
        assert_eq!(err.to_string(), "3 is not None : still there");

        case.assertIsNotNone(&v!(3), "").unwrap();
        assert!(case.assertIsNotNone(&null, "").is_err());

        case.assertIn(&v!(1), &v!([1, 2]), "").unwrap();
        case.assertIn(&v!("b"), &v!("abc"), "").unwrap();
        case.assertIn(&v!("k"), &v!({"k": 1}), "").unwrap();
        let err = case.assertIn(&v!(3), &v!([1, 2]), "").unwrap_err();
        assert_eq!(err.to_string(), "3 not found in [1, 2]");

        case.assertNotIn(&v!(3), &v!([1, 2]), "").unwrap();
        assert!(case.assertNotIn(&v!(1), &v!([1, 2]), "").is_err());

        case.assertGreater(&v!(3), &v!(2), "").unwrap();
        case.assertLessEqual(&v!(2), &v!(2), "").unwrap();
        assert!(case.assertLess(&v!(3), &v!(2), "").is_err());
    }

    #[test]
    fn test_assert_almost_equal() {
        let case = test_case("test_x");
        case.assertAlmostEqual(1.1, 1.1, 7, "", None).unwrap();
        case.assertAlmostEqual(1.1, 1.10000001, 7, "", None).unwrap();
        assert!(case.assertAlmostEqual(1.1, 1.2, 7, "", None).is_err());
        // the delta form wins over places
        case.assertAlmostEqual(1.1, 1.5, 7, "", Some(0.5)).unwrap();
        assert!(case.assertAlmostEqual(1.1, 1.5, 7, "", Some(0.2)).is_err());

        case.assertNotAlmostEqual(1.1, 1.2, 7, "", None).unwrap();
        assert!(case.assertNotAlmostEqual(1.1, 1.1, 7, "", None).is_err());
        case.assertNotAlmostEqual(1.1, 1.5, 7, "", Some(0.2)).unwrap();
        assert!(case.assertNotAlmostEqual(1.1, 1.5, 7, "", Some(0.5)).is_err());
    }

    #[tokio::test]
    async fn test_assert_raises_guard() {
        let mut case = test_case("test_x");

        // the expected exception is returned (the `cm.exception`)
        let err = case
            .assertRaises(ExpectedException::validation_error(), |_case| {
                Box::pin(async { Err(assert_error()) })
            })
            .await
            .unwrap();
        assert!(matches!(err, OdooError::ValidationError(_)));

        // a wrong exception is re-raised
        let err = case
            .assertRaises(ExpectedException::user_error(), |_case| {
                Box::pin(async { Err(assert_error()) })
            })
            .await
            .unwrap_err();
        assert!(matches!(err, OdooError::ValidationError(_)));

        // nothing raised: the assert fails
        let err = case
            .assertRaises(ExpectedException::user_error(), |_case| {
                Box::pin(async { Ok(()) })
            })
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "UserError not raised");

        // the family matcher covers the four UserError subclasses
        let err = case
            .assertRaises(ExpectedException::user_error_family(), |_case| {
                Box::pin(async { Err(OdooError::access("no way")) })
            })
            .await
            .unwrap();
        assert!(matches!(err, OdooError::AccessError(_)));

        // assertRaisesRegex adds the pattern check
        let err = case
            .assertRaisesRegex(ExpectedException::validation_error(), "1 != [0-9]", |_case| {
                Box::pin(async { Err(assert_error()) })
            })
            .await
            .unwrap();
        assert!(matches!(err, OdooError::ValidationError(_)));
        assert!(case
            .assertRaisesRegex(ExpectedException::validation_error(), "no match here", |_case| {
                Box::pin(async { Err(assert_error()) })
            })
            .await
            .is_err());
    }

    #[test]
    fn test_subtest_id_and_description() {
        let case = test_case("test_x");
        let params = v!({"x": 1}).as_object().unwrap().clone();
        let subtest = _SubTest::new(&case, Some("with x".to_string()), params);
        assert_eq!(
            subtest.id(),
            "odoo.addons.test_tests.tests.test_case.TestCase.test_x [with x] (x=1)"
        );
        assert_eq!(subtest.description(), "TestCase.test_x [with x] (x=1)");
        assert_eq!(subtest.logger_name(), "odoo.addons.test_tests.tests.test_case");

        let subtest = _SubTest::new(&case, None, Object::new());
        assert_eq!(
            subtest.id(),
            "odoo.addons.test_tests.tests.test_case.TestCase.test_x (<subtest>)"
        );

        // the sentinel `runTest` refuses to run
        assert!(matches!(subtest.runTest(), OdooError::Internal(_)));
    }

    /// A `TestFn` body without captures (`TestEntry.func` is a fn pointer).
    fn ok_body(_ctx: &mut dyn TestContext) -> BoxFuture<'_, OdooResult<()>> {
        Box::pin(async { Ok(()) })
    }

    /// A `TestFn` body that fails with the failureException stand-in
    /// (`case.fail("boom")`, written directly because a `TestFn` body sees
    /// `&mut dyn TestContext`, not the `TestCase` — see the status file).
    fn failing_body(_ctx: &mut dyn TestContext) -> BoxFuture<'_, OdooResult<()>> {
        Box::pin(async { Err(OdooError::validation("boom")) })
    }

    /// Whether the class-skip test's body ran.
    static SKIP_BODY_RAN: LazyLock<AtomicBool> = LazyLock::new(|| AtomicBool::new(false));

    fn skip_body(_ctx: &mut dyn TestContext) -> BoxFuture<'_, OdooResult<()>> {
        SKIP_BODY_RAN.store(true, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }

    #[tokio::test]
    async fn test_run_success_records_and_stops() {
        let mut result = OdooTestResult::new(None);
        let entry = entry();
        let registry = test_case("t").registry.clone();
        let env = Environment::detached(registry.clone());
        let mut case = TestCase::from_entry(&entry, registry.clone(), Cursor::detached("test_db"), env);

        case.run(ok_body, &mut result).await.unwrap();
        assert_eq!(result.tests_run, 1);
        assert!(result.wasSuccessful());
    }

    #[tokio::test]
    async fn test_run_failure_runs_cleanups() {
        let mut result = OdooTestResult::new(None);
        let entry = entry();
        let registry = test_case("t").registry.clone();
        let env = Environment::detached(registry.clone());
        let mut case = TestCase::from_entry(&entry, registry.clone(), Cursor::detached("test_db"), env);
        let order = Arc::new(Mutex::new(Vec::new()));
        let order2 = order.clone();
        case.addCleanup(move |_case| {
            let order = order2.clone();
            Box::pin(async move {
                order.lock().unwrap_or_else(|p| p.into_inner()).push("cleanup1".to_string());
                Ok(())
            })
        });
        let order3 = order.clone();
        case.addCleanup(move |_case| {
            let order = order3.clone();
            Box::pin(async move {
                order.lock().unwrap_or_else(|p| p.into_inner()).push("cleanup2".to_string());
                Ok(())
            })
        });

        case.run(failing_body, &mut result).await.unwrap();
        // recorded as a failure, under the test id
        assert_eq!(result.failures_count(), 1);
        assert_eq!(result.errors_count(), 0);
        assert_eq!(result.tests_run, 1);
        // cleanups ran LIFO even though the test failed
        let ran = order.lock().unwrap_or_else(|p| p.into_inner()).clone();
        assert_eq!(ran, ["cleanup2", "cleanup1"]);
    }

    #[tokio::test]
    async fn test_run_class_skip() {
        let mut result = OdooTestResult::new(None);
        // a class of its own: the class-level state is global, and the tests of this
        // module run in parallel threads
        let entry = entry_named("SkippedCase");
        let registry = test_case("t").registry.clone();
        let env = Environment::detached(registry.clone());
        let mut case = TestCase::from_entry(&entry, registry.clone(), Cursor::detached("test_db"), env);
        set_class_skip(
            (entry.module_path, entry.class_name),
            Some("not ready".to_string()),
        );
        SKIP_BODY_RAN.store(false, Ordering::SeqCst);
        case.run(skip_body, &mut result).await.unwrap();
        assert_eq!(result.skipped, 1);
        assert_eq!(result.tests_run, 1, "startTest runs for a skipped test too");
        assert!(!SKIP_BODY_RAN.load(Ordering::SeqCst), "the method is not called");
        set_class_skip((entry.module_path, entry.class_name), None);
    }

    #[tokio::test]
    async fn test_sub_test_reports_without_aborting() {
        let mut result = OdooTestResult::new(None);
        let mut case = test_case("test_something");

        let params = v!({"x": 1}).as_object().unwrap().clone();
        case.sub_test(Some("first".to_string()), params, &mut result, |_case| {
            Box::pin(async { Err(assert_error()) })
        })
        .await;
        // the subtest failure does not abort the caller, and is recorded
        // under the subtest id, prefixed with the parent id
        assert_eq!(result.failures_count(), 1);
        let (id, _message) = result.failures.iter().next().unwrap();
        assert_eq!(
            id,
            "odoo.addons.test_tests.tests.test_case.TestCase.test_something [first] (x=1)"
        );
        assert!(case.subtest.is_none(), "the subtest stack is restored after the block");
    }

    #[tokio::test]
    async fn test_sub_test_params_merge_from_parent() {
        let mut result = OdooTestResult::new(None);
        let mut case = test_case("test_something");

        let seen = Arc::new(Mutex::new(None::<Object>));
        let seen2 = seen.clone();
        let outer_params = v!({"a": 1, "b": 2}).as_object().unwrap().clone();
        let mut inner_result = OdooTestResult::new(None);
        case.sub_test(None, outer_params, &mut result, move |case| {
            let seen = seen2.clone();
            Box::pin(async move {
                // nested subTest: the parent's params are inherited, the
                // child's override them
                let inner_params = v!({"b": 3, "c": 4}).as_object().unwrap().clone();
                case.sub_test(None, inner_params, &mut inner_result, move |case| {
                    let seen = seen.clone();
                    Box::pin(async move {
                        *seen.lock().unwrap_or_else(|p| p.into_inner()) =
                            Some(case.subtest.as_ref().expect("inside a subtest").params.clone());
                        Ok(())
                    })
                })
                .await;
                Ok(())
            })
        })
        .await;
        let seen = seen.lock().unwrap_or_else(|p| p.into_inner()).clone().expect("ran");
        // `b` overridden, `a` inherited, `c` added
        assert_eq!(seen.get("b"), Some(&v!(3)));
        assert_eq!(seen.get("a"), Some(&v!(1)));
        assert_eq!(seen.get("c"), Some(&v!(4)));
        assert!(case.subtest.is_none(), "the subtest stack is restored after the block");
    }

    #[test]
    fn test_canonical_tag() {
        let case = test_case("test_a");
        // `tag = f'{tag}/{module}'` from an empty tag: the tag starts with '/'
        assert_eq!(
            case.get_canonical_tag(None),
            "/test_tests/tests/test_case.py:TestCase.test_a"
        );
        assert_eq!(case.canonical_tag(), case.get_canonical_tag(None));
        let metadata = case.get_log_metadata(None);
        assert_eq!(
            metadata.get("canonical_tag").unwrap().as_str().unwrap(),
            "/test_tests/tests/test_case.py:TestCase.test_a"
        );
        assert_eq!(
            TestCase::_make_canonical_tag("", Some("mod"), Some("Cls"), Some("test_m"), Some("p1,p2")),
            "/mod:Cls.test_m[p1,p2]"
        );
    }

    #[tokio::test]
    async fn test_do_class_cleanups_collects_errors() {
        let class: ClassKey = ("odoo.addons.test_tests.tests.test_case", "WithCleanups");
        addClassCleanup(class, || Box::pin(async { Ok(()) }));
        addClassCleanup(class, || Box::pin(async { Err(OdooError::internal("cleanup failed")) }));
        doClassCleanups(class).await;
        let exceptions = take_class_tear_down_exceptions(class);
        assert_eq!(exceptions.len(), 1);
        assert_eq!(exceptions[0].to_string(), "cleanup failed");
        // the list is reset by the next round
        assert!(take_class_tear_down_exceptions(class).is_empty());
    }

    /// A logger that accepts everything and prints nothing, so the
    /// `log_enabled!` gates of the framework behave like with a backend.
    struct EnabledNopLogger;
    impl log::Log for EnabledNopLogger {
        fn enabled(&self, _metadata: &log::Metadata) -> bool {
            true
        }
        fn log(&self, _record: &log::Record) {}
        fn flush(&self) {}
    }

    static INSTALL_TEST_LOGGER: std::sync::Once = std::sync::Once::new();

    fn install_test_logger() {
        INSTALL_TEST_LOGGER.call_once(|| {
            let _ = log::set_boxed_logger(Box::new(EnabledNopLogger));
        });
        log::set_max_level(log::LevelFilter::Info);
    }

    #[tokio::test]
    async fn test_handle_class_set_up_without_hooks() {
        install_test_logger();
        let mut result = OdooTestResult::new(None);
        let entry = entry();
        // no class hooks registered: the base TestCase's setUpClass is a no-op
        handleClassSetUp(&entry, &mut result).await.unwrap();
        assert!(result.wasSuccessful());
        assert!(!class_setup_failed((entry.module_path, entry.class_name)));
        set_class_setup_failed((entry.module_path, entry.class_name), false);
    }

    #[tokio::test]
    async fn test_handle_class_set_up_with_failing_hook() {
        install_test_logger();
        let mut result = OdooTestResult::new(None);
        let entry = entry_named("FailingSetupClass");
        let class: ClassKey = (entry.module_path, entry.class_name);
        register_class_hooks(
            class,
            ClassHooks {
                setUpClass: || Box::pin(async { Err(OdooError::internal("no database here")) }),
                tearDownClass: || Box::pin(async { Ok(()) }),
            },
        );
        handleClassSetUp(&entry, &mut result).await.unwrap();
        // the failure is reported on an ErrorHolder named `setUpClass (class)`
        assert_eq!(result.errors_count(), 1);
        let (id, message) = result.errors.iter().next().unwrap();
        assert_eq!(id, "setUpClass (odoo.addons.test_tests.tests.test_case.FailingSetupClass)");
        assert_eq!(message, "no database here");
        assert!(class_setup_failed(class));
        set_class_setup_failed(class, false);
    }

    #[tokio::test]
    async fn test_tear_down_previous_class() {
        install_test_logger();
        let mut result = OdooTestResult::new(None);
        let entry = entry_named("TeardownClass");
        let class: ClassKey = (entry.module_path, entry.class_name);
        result.previous_test_class = Some(class);
        register_class_hooks(
            class,
            ClassHooks {
                setUpClass: || Box::pin(async { Ok(()) }),
                tearDownClass: || Box::pin(async { Err(OdooError::internal("tear down failed")) }),
            },
        );
        // same class as the running test: nothing happens
        tearDownPreviousClass(Some(&entry), &mut result).await.unwrap();
        assert!(result.wasSuccessful());

        // another class: the previous one is torn down, its failure reported
        let mut other = entry.clone();
        other.class_name = "OtherClass";
        tearDownPreviousClass(Some(&other), &mut result).await.unwrap();
        assert_eq!(result.errors_count(), 1);
        let (id, message) = result.errors.iter().next().unwrap();
        assert_eq!(id, "tearDownClass (odoo.addons.test_tests.tests.test_case.TeardownClass)");
        assert_eq!(message, "tear down failed");
    }

    #[tokio::test]
    async fn test_create_class_or_module_level_exception_skips() {
        let mut result = OdooTestResult::new(None);
        create_class_or_module_level_exception(
            &mut result,
            &skip_test("later"),
            "setUpClass",
            "some.Class",
            None,
        );
        assert_eq!(result.skipped, 1);
        assert_eq!(result.errors_count(), 0);
    }

    #[test]
    fn test_context_accessors() {
        let case = test_case("test_x");
        assert_eq!(case.db_name(), "test_db");
        assert_eq!(case.test_params(), &[] as &[(char, String)]);
        assert_eq!(case.test_modules(), &[] as &[String]);
        assert_eq!(case.registry().db_name, "test_db");
        assert_eq!(case.id(), "odoo.addons.test_tests.tests.test_case.TestCase.test_x");
        assert_eq!(case.description(), "TestCase.test_x");
        assert_eq!(case.logger_name(), "odoo.addons.test_tests.tests.test_case");
        assert!(case.shortDescription().is_none());
        // the failureException stand-in
        assert!(matches!(case.fail("x"), OdooError::ValidationError(_)));
        assert!(is_skip_test(&case.skipTest("x")));
    }

    #[test]
    fn test_expected_exception_display() {
        assert_eq!(ExpectedException::user_error().to_string(), "UserError");
        assert!(ExpectedException::user_error().matches(&OdooError::user("no")));
        assert!(!ExpectedException::user_error().matches(&OdooError::validation("no")));
        assert!(ExpectedException::any_error().matches(&OdooError::internal("whatever")));
    }
}
