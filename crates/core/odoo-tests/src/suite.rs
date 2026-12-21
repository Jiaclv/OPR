//! Port of `odoo/tests/suite.py` (unit: tests-core).
//!
//! Python vendors `unittest.TestSuite` as two classes (`TestSuite` and its
//! `OdooSuite` subclass); the port has one [`OdooSuite`] type carrying the
//! base methods of `TestSuite` and the `OdooSuite` overrides of
//! `_handleClassSetUp` / `_tearDownPreviousClass` (the only suite class Odoo
//! ever builds — `loader.make_suite`).
//!
//! This file also defines the crate-wide test contract shared with the other
//! units of `odoo-tests` (`case.rs`, unit tests-case, implements the running
//! side; see the status file, "For the integrator"):
//!
//! - [`TestEntry`]: one registered test — the stand-in for a TestCase
//!   instance bound to one `test_*` method. An addon crate exports its tests
//!   as `pub fn tests() -> Vec<TestEntry>` (the same idea as
//!   `odoo_orm::addon::AddonDef::models`), and `loader.make_suite` receives
//!   them as `&[(addon_name, tests)]`.
//! - [`TestFn`] / [`TestContext`]: the body of a test and the environment it
//!   runs against (`case.rs` implements `TestContext`).
//! - [`Test`]: what a result reads from a test object (id, description,
//!   logger name); `case.rs` implements it for its `_SubTest`.

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use odoo::prelude::*;

use crate::result::OdooTestResult;

/// The boxed future of an async helper (the same shape as
/// `odoo_orm::method::BoxedMethod`).
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The body of one test: the Python bound method
/// `getattr(test, test._testMethodName)`. Object-safe (a `&mut dyn
/// TestContext` receiver) and callable by name through [`TestEntry`].
pub type TestFn = for<'a> fn(&'a mut dyn TestContext) -> BoxFuture<'a, OdooResult<()>>;

/// The environment a running test sees — the `self` of a Python TestCase
/// (`BaseCase.registry` / `.env` / `.cr`, plus the selection state
/// `TagsSelector.check` wrote back on the test). Implemented by the `case.rs`
/// machinery (unit tests-case); test bodies are [`TestFn`]s receiving
/// `&mut dyn TestContext`.
pub trait TestContext: Send {
    /// The database the test runs on (`self.registry.db_name`).
    fn db_name(&self) -> &str;
    /// `self.registry`
    fn registry(&self) -> &odoo_orm::registry::Registry;
    /// `self.env.cr`
    fn cr(&self) -> &odoo::sql_db::Cursor;
    /// `self.env`
    fn env(&self) -> &odoo_orm::environments::Environment;
    /// `self._test_params`, filled by `TagsSelector::check` (parameterized
    /// tests): the `(sign, parameters)` of every matching parametric tag.
    fn test_params(&self) -> &[(char, String)];
    /// `self._test_modules`, filled by `TagsSelector::check` (`CrossModule`
    /// tests): the modules the test runs against.
    fn test_modules(&self) -> &[String];
}

/// `test.test_tags`: the `@tagged(...)` tags of a test (`standard`,
/// `at_install` / `post_install`, custom ones). Python stores a `set`; the
/// order is never significant.
pub type Tags = Vec<String>;

/// One registered test: the port's stand-in for a TestCase instance bound to
/// one `test_*` method (`loader.get_module_test_cases`). The fields map the
/// TestCase attributes the framework reads; the last three are the runtime
/// selection state Python stores *on* the test object (`_test_params`,
/// `_test_modules`, `is_test_all`) — `TagsSelector::check` writes them back
/// through `&mut TestEntry` exactly like the Python writes its attributes.
#[derive(Clone, Debug)]
pub struct TestEntry {
    /// `test.__class__.__name__`: the TestCase class the method belongs to.
    pub class_name: &'static str,
    /// `test._testMethodName`.
    pub name: &'static str,
    /// `test.test_module`: the addon the test is defined in
    /// (`__init_subclass__` sets it from `__module__.split('.')[2]`).
    pub module: &'static str,
    /// `test.__module__` (e.g. `odoo.addons.sale.tests.test_sale_flow`): the
    /// `/module/file.py` filters of the tag selector match against it.
    pub module_path: &'static str,
    /// `test.test_tags`: the `@tagged(...)` tags, defaults
    /// `['standard', 'post_install']` like `BaseCase`.
    pub tags: Tags,
    /// `getattr(test, 'test_sequence', 0)`: the sort key of `loader.make_suite`.
    pub sequence: i64,
    /// `hasattr(test, '_cross_module')`: a `common.CrossModule` test.
    pub cross_module: bool,
    /// `isinstance(test, common.HttpCase)`, read by `OdooSuite::has_http_case`.
    pub is_http_case: bool,
    /// The test body (`getattr(test, test._testMethodName)`).
    pub func: TestFn,
    /// `_test_params`: `(sign, parameters)` of the matching parametric tags.
    pub test_params: Vec<(char, String)>,
    /// `_test_modules`: the modules a cross-module test runs against.
    pub test_modules: Vec<String>,
    /// `is_test_all`: set while selecting cross-module tests.
    pub is_test_all: bool,
}

impl TestEntry {
    /// A new entry with the given descriptor; the selection state starts
    /// empty, like a fresh TestCase instance (`test_sequence` 0, not
    /// cross-module, not an HttpCase).
    pub fn new(
        class_name: &'static str,
        name: &'static str,
        module: &'static str,
        module_path: &'static str,
        tags: Tags,
        func: TestFn,
    ) -> TestEntry {
        TestEntry {
            class_name,
            name,
            module,
            module_path,
            tags,
            sequence: 0,
            cross_module: false,
            is_http_case: false,
            func,
            test_params: Vec::new(),
            test_modules: Vec::new(),
            is_test_all: false,
        }
    }
}

/// A test object the result records — unittest passes `TestCase` instances,
/// `_SubTest`s and `_ErrorHolder`s to the same result methods; the port
/// reduces them to the three things `OdooTestResult` reads.
pub trait Test: Send + Sync {
    /// `test.id()`
    fn id(&self) -> String;
    /// `result.getDescription(test)` (the `isinstance` branches of the Python
    /// method moved into the implementations).
    fn description(&self) -> String;
    /// `test.__module__`, the logger name of `result.log` (`_ErrorHolder` has
    /// none of its own and falls back to its class's module).
    fn logger_name(&self) -> String;
    /// `issubclass(err[0], test.failureException)`: whether an error raised by
    /// this test counts as a *failure* (an assert) rather than an error.
    /// Python's `failureException` is `AssertionError`; the port's assertion
    /// helpers raise `Validation` errors (contract with unit tests-case,
    /// which may override this for its own assert machinery).
    fn is_failure_exception(&self, err: &OdooError) -> bool {
        matches!(err, OdooError::ValidationError(_))
    }
}

impl Test for TestEntry {
    /// `TestCase.id()`: `"%s.%s.%s" % (__module__, class, method)`.
    fn id(&self) -> String {
        format!("{}.{}.{}", self.module_path, self.class_name, self.name)
    }

    /// `getDescription` of a TestCase: `"Class.method"` (the module name is
    /// already in the logger name).
    fn description(&self) -> String {
        format!("{}.{}", self.class_name, self.name)
    }

    /// `test.__module__`.
    fn logger_name(&self) -> String {
        self.module_path.to_string()
    }
}

/// `_ErrorHolder`: placeholder for a TestCase inside a result. As far as a
/// result is concerned, this looks exactly like a unit test. Used to insert
/// setUpClass/tearDownClass errors into a test suite run.
///
/// Inspired by the ErrorHolder from Twisted:
/// <http://twistedmatrix.com/trac/browser/trunk/twisted/trial/runner.py>
#[derive(Debug, Clone)]
pub struct ErrorHolder {
    /// The `f'{method_name} ({parent})'` description.
    pub description: String,
}

impl ErrorHolder {
    /// `_ErrorHolder(description)`.
    pub fn new(description: impl Into<String>) -> ErrorHolder {
        ErrorHolder { description: description.into() }
    }
}

impl Test for ErrorHolder {
    /// `id()`: the description itself (`failureException` is `None`, like the
    /// Python — this test-like object is never really run).
    fn id(&self) -> String {
        self.description.clone()
    }

    fn description(&self) -> String {
        self.description.clone()
    }

    /// No `__module__` of its own: the logger falls back to the class's
    /// module, `odoo.tests.suite`.
    fn logger_name(&self) -> String {
        "odoo.tests.suite".to_string()
    }
}

/// `_previousTestClass`: the TestCase class of the previous test, as
/// `(module_path, class_name)` (Python holds the class object itself).
pub type PreviousTestClass = (&'static str, &'static str);

/// One element of a suite: a test or a nested suite
/// (`BaseTestSuite._tests` holds both in Python).
#[derive(Clone, Debug)]
pub enum SuiteItem {
    Test(TestEntry),
    Suite(OdooSuite),
}

/// `suite.TestSuite` + `suite.OdooSuite`: a composite test consisting of a
/// number of TestCases. For use, create an instance, then add test case
/// instances. When all tests have been added, the suite can be passed to a
/// runner; it will run the individual test cases in the order in which they
/// were added, aggregating the results.
#[derive(Clone, Debug, Default)]
pub struct OdooSuite {
    /// `_tests`: the tests and nested suites, in addition order.
    pub tests: Vec<SuiteItem>,
}

// The unittest API keeps its camelCase names (they are called by name from
// the other units, exactly like the Python calls them).
#[allow(non_snake_case)]
impl OdooSuite {
    /// `TestSuite(*tests)`: a new, empty suite (`Default` for the no-argument
    /// form).
    pub fn new() -> OdooSuite {
        OdooSuite { tests: Vec::new() }
    }

    /// `addTest(test)`: add a test or a nested suite to the suite. The Python
    /// raises `TypeError` for any other object; the [`SuiteItem`] enum makes
    /// that unrepresentable.
    pub fn addTest(&mut self, test: SuiteItem) {
        self.tests.push(test);
    }

    /// `__iter__`: the tests and nested suites, in addition order.
    pub fn iter(&self) -> impl Iterator<Item = &SuiteItem> {
        self.tests.iter()
    }

    /// `__len__`
    pub fn len(&self) -> usize {
        self.tests.len()
    }

    /// `__bool__`
    pub fn is_empty(&self) -> bool {
        self.tests.is_empty()
    }

    /// `countTestCases()`: the number of tests this suite holds, recursing
    /// into nested suites.
    pub fn countTestCases(&self) -> usize {
        self.tests
            .iter()
            .map(|item| match item {
                SuiteItem::Test(_) => 1,
                SuiteItem::Suite(suite) => suite.countTestCases(),
            })
            .sum()
    }

    /// `TestSuite.run(result, debug=False)`: run every test of the suite,
    /// with the per-class setUp/tearDown and the failure-retry logic
    /// (`ODOO_TEST_FAILURE_RETRIES` retries per test). The parts that touch
    /// `odoo.modules.module.current_test` (unit modules-loading) and the
    /// TestCase machinery (unit tests-case: `_classSetupFailed`, running the
    /// test method, re-creating a test between retries — Python lines
    /// 52-83) are `todo!()`; the `todo!()` seams make the rest of the ported
    /// flow unreachable, hence the allow.
    #[allow(unreachable_code)]
    pub async fn run(&self, result: &mut OdooTestResult) -> OdooResult<()> {
        let default_tests_run_count =
            std::env::var("ODOO_TEST_FAILURE_RETRIES").ok().and_then(|v| v.parse::<i64>().ok()).unwrap_or(0) + 1;
        for item in self.iter() {
            if result.should_stop {
                break;
            }
            let test = match item {
                SuiteItem::Test(test) => test,
                SuiteItem::Suite(_) => {
                    return Err(OdooError::internal(
                        "assert isinstance(test, TestCase): a nested suite cannot be run",
                    ))
                }
            };
            self._tearDownPreviousClass(Some(test), result).await?;
            todo!(
                "TODO(port): suite.py:48 sets odoo.modules.module.current_test = test (unit \
                 modules-loading); suite.py:52-83 checks the class setup state and runs/retries \
                 the test (unit tests-case); ODOO_TEST_FAILURE_RETRIES={}",
                default_tests_run_count
            );
            self._handleClassSetUp(test, result).await?;
            result.previous_test_class = Some((test.module_path, test.class_name));
        }
        self._tearDownPreviousClass(None, result).await?;
        todo!("TODO(port): suite.py:86 sets odoo.modules.module.current_test = None (unit modules-loading)");
        Ok(())
    }

    /// `OdooSuite._handleClassSetUp` (suite.py:199): run the base class setup
    /// under `result.collectStats` when the stats logger is enabled.
    async fn _handleClassSetUp(&self, test: &TestEntry, result: &mut OdooTestResult) -> OdooResult<()> {
        let previous_test_class = result.previous_test_class;
        // `hasattr(result, 'stats')` is always true for the port's result.
        let collect = previous_test_class != Some((test.module_path, test.class_name))
            && log::log_enabled!(target: "odoo.tests.stats", log::Level::Info);
        if !collect {
            return self._handleClassSetUp_base(test, result).await;
        }
        let test_id = format!("{}.{}.setUpClass", test.module_path, test.class_name);
        // `with result.collectStats(test_id): ...` — enter/exit around the body
        let started = result.collect_stats_enter();
        let out = self._handleClassSetUp_base(test, result).await;
        if out.is_ok() {
            result.collect_stats_exit(&test_id, started);
        }
        out
    }

    /// `TestSuite._handleClassSetUp` (suite.py:89): run `setUpClass` once per
    /// class. The class-level state it works on (`_classSetupFailed`,
    /// `doClassCleanups`, `tearDown_exceptions`) belongs to the TestCase
    /// machinery of `case.rs` — unit tests-case.
    async fn _handleClassSetUp_base(&self, test: &TestEntry, result: &mut OdooTestResult) -> OdooResult<()> {
        let _ = (test, result);
        todo!(
            "TODO(port): suite.py:89 uses the TestCase class machinery setUpClass/doClassCleanups \
             (unit tests-case)"
        )
    }

    /// `OdooSuite._tearDownPreviousClass` (suite.py:214): run the class
    /// teardown under `result.collectStats` when the stats logger is enabled.
    async fn _tearDownPreviousClass(&self, test: Option<&TestEntry>, result: &mut OdooTestResult) -> OdooResult<()> {
        let previous_test_class = result.previous_test_class;
        // `type(test)` of None never equals the previous class, and
        // `hasattr(result, 'stats')` is always true for the port's result.
        let changed_class = match (previous_test_class, test) {
            (Some(previous), Some(test)) => previous != (test.module_path, test.class_name),
            (Some(_), None) => true,
            _ => false,
        };
        let collect = changed_class && log::log_enabled!(target: "odoo.tests.stats", log::Level::Info);
        if !collect {
            return self._tearDownPreviousClass_base(test, result).await;
        }
        let (previous_module, previous_class) = previous_test_class.expect("checked above");
        let test_id = format!("{}.{}.tearDownClass", previous_module, previous_class);
        // `with result.collectStats(test_id): ...` — enter/exit around the body
        let started = result.collect_stats_enter();
        let out = self._tearDownPreviousClass_base(test, result).await;
        if out.is_ok() {
            result.collect_stats_exit(&test_id, started);
        }
        out
    }

    /// `TestSuite._tearDownPreviousClass` (suite.py:130): run `tearDownClass`
    /// of the previous class. The class-level state it works on belongs to
    /// the TestCase machinery of `case.rs` — unit tests-case.
    async fn _tearDownPreviousClass_base(&self, test: Option<&TestEntry>, result: &mut OdooTestResult) -> OdooResult<()> {
        let _ = (test, result);
        todo!(
            "TODO(port): suite.py:130 uses the TestCase class machinery tearDownClass/doClassCleanups \
             (unit tests-case)"
        )
    }

    /// `_createClassOrModuleLevelException` (suite.py:118): report an
    /// exception raised by setUpClass/tearDownClass as an error of an
    /// [`ErrorHolder`] named `'{method_name} ({parent})'`.
    ///
    /// The Python distinguishes `case.SkipTest` (unit tests-case) and passes
    /// `sys.exc_info()` around as `info`; the port has no skip error variant
    /// and no traceback tuples yet, so every setup exception is reported as
    /// an error (see the status file, Deviations).
    pub fn _createClassOrModuleLevelException(
        &self,
        result: &mut OdooTestResult,
        exception: &OdooError,
        method_name: &str,
        parent: &str,
        info: Option<&OdooError>,
    ) {
        let error_name = format!("{method_name} ({parent})");
        let error = ErrorHolder::new(error_name);
        result.addError(&error, info.unwrap_or(exception));
    }

    /// `OdooSuite.has_http_case`: whether any test of the (non-empty) suite
    /// is an `HttpCase`.
    pub fn has_http_case(&self) -> bool {
        self.countTestCases() > 0
            && self
                .iter()
                .any(|item| matches!(item, SuiteItem::Test(test) if test.is_http_case))
    }
}

impl fmt::Display for OdooSuite {
    /// `BaseTestSuite.__str__`: `"<%s tests=%s>"`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<odoo.tests.suite.OdooSuite tests={}>", self.tests.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_test(_ctx: &mut dyn TestContext) -> BoxFuture<'_, OdooResult<()>> {
        Box::pin(async { Ok(()) })
    }

    fn entry(class_name: &'static str, name: &'static str, module: &'static str) -> TestEntry {
        TestEntry::new(
            class_name,
            name,
            module,
            "odoo.addons.test_tests.tests.test_tests_tags",
            vec!["standard".to_string(), "post_install".to_string()],
            dummy_test,
        )
    }

    #[test]
    fn test_suite_basics() {
        let mut suite = OdooSuite::new();
        assert!(suite.is_empty());
        assert_eq!(suite.countTestCases(), 0);
        assert_eq!(suite.to_string(), "<odoo.tests.suite.OdooSuite tests=0>");

        suite.addTest(SuiteItem::Test(entry("TestA", "test_1", "test_tests")));
        suite.addTest(SuiteItem::Test(entry("TestA", "test_2", "test_tests")));
        assert_eq!(suite.len(), 2);
        assert_eq!(suite.countTestCases(), 2);
        assert!(!suite.has_http_case());

        // a nested suite counts its own tests (BaseTestSuite recursion)
        let mut nested = OdooSuite::new();
        nested.addTest(SuiteItem::Test(entry("TestB", "test_3", "test_tests")));
        suite.addTest(SuiteItem::Suite(nested));
        assert_eq!(suite.countTestCases(), 3);
        assert_eq!(suite.iter().count(), 3);
    }

    #[test]
    fn test_has_http_case() {
        let mut suite = OdooSuite::new();
        // an empty suite has no http case (`countTestCases() and any(...)`)
        assert!(!suite.has_http_case());

        let mut http_entry = entry("TestHttp", "test_url_open", "test_tests");
        http_entry.is_http_case = true;
        suite.addTest(SuiteItem::Test(http_entry));
        assert!(suite.has_http_case());

        // a nested suite is not an HttpCase instance, like Python's isinstance
        let mut plain = OdooSuite::new();
        plain.addTest(SuiteItem::Test(entry("TestPlain", "test_x", "test_tests")));
        suite.addTest(SuiteItem::Suite(plain));
        assert!(suite.has_http_case());

        let mut only_nested = OdooSuite::new();
        let mut http_nested = OdooSuite::new();
        let mut http_entry = entry("TestHttp", "test_url_open", "test_tests");
        http_entry.is_http_case = true;
        http_nested.addTest(SuiteItem::Test(http_entry));
        only_nested.addTest(SuiteItem::Suite(http_nested));
        // the http case is not a direct item of the suite: not detected
        assert!(!only_nested.has_http_case());
    }

    #[test]
    fn test_error_holder() {
        let error = ErrorHolder::new("setUpClass (odoo.addons.test_tests.tests.test_tests_tags.TestA)");
        assert_eq!(error.id(), "setUpClass (odoo.addons.test_tests.tests.test_tests_tags.TestA)");
        assert_eq!(error.description(), error.id());
        assert_eq!(error.logger_name(), "odoo.tests.suite");
    }

    #[test]
    fn test_entry_id_and_description() {
        let test = entry("TestSetTags", "test_set_tags_empty", "test_tests");
        // TestCase.id(): module.class.method
        assert_eq!(test.id(), "odoo.addons.test_tests.tests.test_tests_tags.TestSetTags.test_set_tags_empty");
        // getDescription(): Class.method
        assert_eq!(test.description(), "TestSetTags.test_set_tags_empty");
        assert_eq!(test.logger_name(), "odoo.addons.test_tests.tests.test_tests_tags");
    }
}
