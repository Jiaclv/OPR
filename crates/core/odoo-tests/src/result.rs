//! Port of `odoo/tests/result.py` (unit: tests-core).
//!
//! `OdooTestResult` is inspired from `unittest.TextTestResult`: instead of a
//! stream, the logging system is used, and no list of failures is kept (just
//! a count — the failure is logged immediately).
//!
//! Deviations from the Python, all stemming from Rust having no traceback
//! frames and no mutable global logging registry: `_exc_info_to_string`
//! formats the exception line only (`"{type}: {message}"`), the traceback
//! frame helpers (`_is_relevant_tb_level`, `_count_relevant_tb_levels`) are
//! dropped, `getErrorCallerInfo` is always `None`, `log` routes through the
//! `log` facade by target name (no `findCaller`/`makeRecord`), and
//! `ODOO_TEST_MAX_FAILED_TESTS` is a `LazyLock` instead of an import-time
//! constant (see the status file).

use std::collections::HashSet;
use std::fmt;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use indexmap::IndexMap;
use regex::Regex;

use odoo::prelude::*;
use odoo::sql_db::sql_counter;

use crate::suite::{PreviousTestClass, Test};

pub const STDOUT_LINE: &str = "\nStdout:\n%s";
pub const STDERR_LINE: &str = "\nStderr:\n%s";

/// `ODOO_TEST_MAX_FAILED_TESTS = max(1, int(env['ODOO_TEST_MAX_FAILED_TESTS']
/// or sys.maxsize))` — evaluated once, at first use (Python: at import).
pub static ODOO_TEST_MAX_FAILED_TESTS: LazyLock<i64> = LazyLock::new(|| {
    std::env::var("ODOO_TEST_MAX_FAILED_TESTS")
        .ok()
        .and_then(|value| value.parse::<i64>().ok())
        .map(|value| value.max(1))
        .unwrap_or(i64::MAX)
});

/// `real_time = time.time.__call__`: the epoch time, in seconds.
pub fn real_time() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64())
        .unwrap_or(0.0)
}

/// `Stat`: the time and query count of one test (a NamedTuple in Python).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stat {
    pub time: f64,
    pub queries: i64,
}

impl Stat {
    /// `Stat(time=.., queries=..)`
    pub fn new(time: f64, queries: i64) -> Stat {
        Stat { time, queries }
    }
}

impl std::ops::Add for Stat {
    /// `__add__`: component-wise. (The Python also accepts a bare `0` on the
    /// right side, a defensive branch nothing exercises.)
    type Output = Stat;

    fn add(self, other: Stat) -> Stat {
        Stat { time: self.time + other.time, queries: self.queries + other.queries }
    }
}

/// `test.id()` of an addons test: `odoo.addons.<module>.tests.<class>.<method>`.
static TEST_ID_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^odoo\.addons\.(?<module>[^.]+)\.tests\.(?<class>.+)\.(?<method>[^.]+)$").unwrap()
});

/// `stats_logger = logging.getLogger('odoo.tests.stats')` — the logger name
/// is the `log` target.
const STATS_TARGET: &str = "odoo.tests.stats";

/// This class is inspired from TextTestResult and modifies TestResult.
/// Instead of using a stream, we are using the logger.
///
/// `unittest.TestResult`: Holder for test result information.
///
/// Test results are automatically managed by the TestCase and TestSuite
/// classes, and do not need to be explicitly manipulated by writers of tests.
///
/// This version does not hold a list of failure but just a count since the
/// failure is logged immediately. This version is also simplified to better
/// match our use cases.
#[derive(Debug, Default)]
pub struct OdooTestResult {
    /// `failures`: `(test_id, message)` of every failed test.
    pub failures: HashSet<(String, String)>,
    /// `errors`: `(test_id, message)` of every errored test.
    pub errors: HashSet<(String, String)>,
    /// `testsRun`
    pub tests_run: u64,
    /// `skipped`
    pub skipped: u64,
    /// `tb_locals`: has no effect (Rust renders no tracebacks).
    pub tb_locals: bool,
    /// `time_start`
    pub time_start: Option<f64>,
    /// `queries_start`
    pub queries_start: Option<u64>,
    /// `_soft_fail`
    pub soft_fail: bool,
    /// `had_failure`
    pub had_failure: bool,
    /// `stats`: the per-test `Stat` (`defaultdict(Stat)`), by `test.id()`.
    pub stats: IndexMap<String, Stat>,
    /// `global_report`: the result shared by every worker, if any.
    pub global_report: Option<Arc<Mutex<OdooTestResult>>>,
    /// `shouldStop`
    pub should_stop: bool,
    /// `_previousTestClass`: the class of the previous test, as
    /// `(module_path, class_name)`.
    pub previous_test_class: Option<PreviousTestClass>,
    /// `_moduleSetUpFailed`
    pub module_set_up_failed: bool,
}

// The unittest API keeps its camelCase names: the runner (suite.rs) and the
// case machinery (unit tests-case) call them exactly like the Python does.
#[allow(non_snake_case)]
impl OdooTestResult {
    /// `OdooTestResult(global_report=..)`. `shouldStop` starts as the global
    /// report's (`self.global_report and self.global_report.shouldStop`).
    pub fn new(global_report: Option<Arc<Mutex<OdooTestResult>>>) -> OdooTestResult {
        let should_stop = global_report
            .as_ref()
            .map(|global| global.lock().expect("test result mutex").should_stop)
            .unwrap_or(false);
        OdooTestResult { global_report, should_stop, ..Default::default() }
    }

    pub fn failures_count(&self) -> usize {
        self.failures.len()
    }

    pub fn errors_count(&self) -> usize {
        self.errors.len()
    }

    pub fn total_errors_count(&self) -> usize {
        let mut result = self.errors_count() + self.failures_count();
        if let Some(global_report) = &self.global_report {
            result += global_report.lock().expect("test result mutex").total_errors_count();
        }
        result
    }

    pub fn _checkShouldStop(&mut self) {
        if self.total_errors_count() as i64 >= *ODOO_TEST_MAX_FAILED_TESTS {
            self._check_should_stop_with(*ODOO_TEST_MAX_FAILED_TESTS);
        }
    }

    /// The body of `_checkShouldStop` with the limit as a parameter (the
    /// constant is read from the environment once; the parameter keeps the
    /// logic testable).
    fn _check_should_stop_with(&mut self, max: i64) {
        // `global_report = self.global_report or self` — the global report is
        // never this result itself (that would deadlock the lock below).
        match self.global_report.clone() {
            Some(global_report) => {
                let mut global_report = global_report.lock().expect("test result mutex");
                if !global_report.should_stop {
                    log::error!(
                        target: "odoo.tests.result",
                        "Test suite halted: max failed tests already reached ({max}). Remaining tests will be skipped.",
                    );
                    global_report.should_stop = true;
                }
            }
            None => {
                if !self.should_stop {
                    log::error!(
                        target: "odoo.tests.result",
                        "Test suite halted: max failed tests already reached ({max}). Remaining tests will be skipped.",
                    );
                    self.should_stop = true;
                }
            }
        }
        self.should_stop = true;
    }

    /// "Called by TestRunner after test run" — a no-op, like the Python
    /// (failures are logged immediately).
    pub fn printErrors(&self) {}

    /// "Called when the given test is about to be run"
    pub fn startTest(&mut self, test: &dyn Test) {
        self.tests_run += 1;
        let description = self.getDescription(test);
        self.log(log::Level::Info, &format!("Starting {description} ..."), Some(test));
        self.time_start = Some(real_time());
        self.queries_start = Some(sql_counter());
    }

    /// "Called when the given test has been run"
    pub fn stopTest(&mut self, test: &dyn Test) {
        if log::log_enabled!(target: STATS_TARGET, log::Level::Info) {
            let time = real_time() - self.time_start.unwrap_or(0.0);
            let queries = sql_counter() as i64 - self.queries_start.unwrap_or(0) as i64;
            self.stats.insert(test.id(), Stat::new(time, queries));
        }
    }

    /// "Called when an error has occurred. 'err' is the raised error."
    pub fn addError(&mut self, test: &dyn Test, err: &OdooError) {
        if self.soft_fail {
            self.had_failure = true;
        } else {
            self.errors.insert((test.id(), err.to_string()));
        }
        self.logError("ERROR", test, err);
        self._checkShouldStop();
    }

    /// "Called when a failure has occurred. 'err' is the raised error."
    pub fn addFailure(&mut self, test: &dyn Test, err: &OdooError) {
        if self.soft_fail {
            self.had_failure = true;
        } else {
            self.failures.insert((test.id(), err.to_string()));
        }
        self.logError("FAIL", test, err);
        self._checkShouldStop();
    }

    pub fn addSubTest(&mut self, test: &dyn Test, subtest: &dyn Test, err: Option<&OdooError>) {
        if let Some(err) = err {
            if test.is_failure_exception(err) {
                self.addFailure(subtest, err);
            } else {
                self.addError(subtest, err);
            }
        }
    }

    /// "Called when a test has completed successfully"
    pub fn addSuccess(&self, _test: &dyn Test) {}

    /// "Called when a test is skipped."
    pub fn addSkip(&mut self, test: &dyn Test, reason: &str) {
        self.skipped += 1;
        let description = self.getDescription(test);
        self.log(log::Level::Info, &format!("skipped {description} : {reason}"), Some(test));
    }

    /// "Tells whether or not this result was a success."
    pub fn wasSuccessful(&self) -> bool {
        self.failures_count() == 0 && self.errors_count() == 0
    }

    /// `_exc_info_to_string`: the text reported for an error. Python formats
    /// the traceback with `traceback.TracebackException`; Rust has no
    /// traceback frames, so this is the exception line only.
    pub fn _exc_info_to_string(&self, err: &OdooError, _test: &dyn Test) -> String {
        format!("{}: {}", err.exception_type(), err)
    }

    /// `__repr__`
    pub fn py_repr(&self) -> String {
        format!(
            "<odoo.tests.result.OdooTestResult run={} errors={} failures={}>",
            self.tests_run,
            self.errors_count(),
            self.failures_count(),
        )
    }

    /// `soft_fail()` used as a context manager. Rust has no context managers,
    /// so `with result.soft_fail(): body` becomes the pair
    /// [`soft_fail_enter`] / [`soft_fail_exit`] around the body: while soft
    /// failures are enabled, `addError`/`addFailure` only set `had_failure`,
    /// and both flags are reset on exit (the Python `finally`).
    pub fn soft_fail_enter(&mut self) {
        self.had_failure = false;
        self.soft_fail = true;
    }

    /// The `finally` of the `soft_fail()` context manager.
    pub fn soft_fail_exit(&mut self) {
        self.soft_fail = false;
        self.had_failure = false;
    }

    /// `update(other)`: merge another test result into this one, only updates
    /// contents.
    pub fn update(&mut self, other: OdooTestResult) {
        self.failures.extend(other.failures);
        self.errors.extend(other.errors);
        self.tests_run += other.tests_run;
        self.skipped += other.skipped;
        self.stats.extend(other.stats);
    }

    /// ``test`` is the running test case; without one, the result itself is
    /// the subject and the record goes to the porting module's logger. Python
    /// resolves the record position with `logger.findCaller` — the `log`
    /// facade routes by target instead.
    pub fn log(&self, level: log::Level, msg: &str, test: Option<&dyn Test>) {
        let target = match test {
            Some(test) => test.logger_name(),
            None => "odoo.tests.result".to_string(),
        };
        log::log!(target: target.as_str(), level, "{msg}");
    }

    pub fn log_stats(&self) {
        if !log::log_enabled!(target: STATS_TARGET, log::Level::Info) {
            return;
        }

        let details = log::log_enabled!(target: STATS_TARGET, log::Level::Debug);
        let (stats_tree, counts) = self._stats_tree(details);

        if details {
            let mut items: Vec<(&String, &Stat)> = stats_tree.iter().collect();
            items.sort_by(|(left, _), (right, _)| left.cmp(right));
            let report: String = items
                .iter()
                .map(|(test, stats)| format!("\t{test}: {:.2}s {} queries\n", stats.time, stats.queries))
                .collect();
            log::debug!(target: STATS_TARGET, "Detailed Tests Report:\n{report}");
        } else {
            let mut items: Vec<(&String, &Stat)> = stats_tree.iter().collect();
            items.sort_by(|(left, _), (right, _)| left.cmp(right));
            for (module, stat) in items {
                log::info!(
                    target: STATS_TARGET,
                    "{}: {} tests {:.2}s {} queries",
                    module,
                    counts.get(module).copied().unwrap_or(0),
                    stat.time,
                    stat.queries,
                );
            }
        }
    }

    /// The `stats_tree` / `counts` of `log_stats`, factored out of it (the
    /// Python builds them inline; keeping them pure makes the aggregation
    /// testable without a logging backend).
    fn _stats_tree(&self, details: bool) -> (IndexMap<String, Stat>, IndexMap<String, i64>) {
        let mut stats_tree: IndexMap<String, Stat> = IndexMap::new();
        let mut counts: IndexMap<String, i64> = IndexMap::new();
        for (test, stat) in &self.stats {
            let Some(r) = TEST_ID_RE.captures(test) else {
                // upgrade has tests at weird paths, ignore them
                continue;
            };

            let add = |tree: &mut IndexMap<String, Stat>, key: String| {
                let entry = tree.entry(key).or_default();
                *entry = *entry + *stat;
            };
            add(&mut stats_tree, r["module"].to_string());
            *counts.entry(r["module"].to_string()).or_insert(0) += 1;
            if details {
                add(&mut stats_tree, format!("{}.{}", &r["module"], &r["class"]));
                add(&mut stats_tree, format!("{}.{}.{}", &r["module"], &r["class"], &r["method"]));
            }
        }
        (stats_tree, counts)
    }

    pub fn getDescription(&self, test: &dyn Test) -> String {
        // the isinstance branches of the Python (`_SubTest`, `TestCase`)
        // moved into the `Test::description` implementations
        test.description()
    }

    /// `collectStats(test_id)` used as a context manager. Rust has no context
    /// managers, so the `with result.collectStats(test_id): body` of the
    /// Python becomes the pair [`collect_stats_enter`] / [`collect_stats_exit`]
    /// around the body:
    ///
    /// ```text
    /// let started = result.collect_stats_enter();
    /// let out = body(result).await?;
    /// result.collect_stats_exit(&test_id, started);
    /// ```
    pub fn collect_stats_enter(&self) -> (f64, u64) {
        (real_time(), sql_counter())
    }

    /// The recording half of [`collect_stats_enter`]: add
    /// `Stat(real_time() - time_start, sql_counter() - queries_before)` under
    /// `test_id` (`self.stats[test_id] += Stat(...)` on the defaultdict). The
    /// Python records after the yield, so a body that errors skips it.
    pub fn collect_stats_exit(&mut self, test_id: &str, started: (f64, u64)) {
        let (time_start, queries_before) = started;
        let entry = self.stats.entry(test_id.to_string()).or_default();
        *entry = *entry + Stat::new(real_time() - time_start, (sql_counter() - queries_before) as i64);
    }

    pub fn logError(&self, flavour: &str, test: &dyn Test, error: &OdooError) {
        let err = self._exc_info_to_string(error, test);
        let caller_infos = self.getErrorCallerInfo(error, test);
        let _ = caller_infos; // Python positions the log record with it
        let line = "=".repeat(70);
        self.log(log::Level::Info, &line, Some(test)); // keep this as info !!!!!!
        let description = self.getDescription(test);
        self.log(log::Level::Error, &format!("{flavour}: {description}\n{err}"), Some(test));
    }

    /// `getErrorCallerInfo`: the `(filename, lineno, method, sinfo)` the
    /// Python extracts from the traceback frames of the test method. Rust has
    /// no traceback frames to walk, so this is always `None` (like the Python
    /// fallback when the test is not a TestCase).
    pub fn getErrorCallerInfo(
        &self,
        error: &OdooError,
        test: &dyn Test,
    ) -> Option<(String, u32, String, Option<String>)> {
        let _ = (error, test);
        None
    }
}

impl fmt::Display for OdooTestResult {
    /// `__str__`
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} failed, {} error(s) of {} tests",
            self.failures_count(),
            self.errors_count(),
            self.tests_run
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::suite::{BoxFuture, TestContext, TestEntry};

    fn dummy_test(_ctx: &mut dyn TestContext) -> BoxFuture<'_, OdooResult<()>> {
        Box::pin(async { Ok(()) })
    }

    fn entry(name: &'static str) -> TestEntry {
        TestEntry::new(
            "TestClass",
            name,
            "test_tests",
            "odoo.addons.test_tests.tests.test_tests_tags",
            vec!["standard".to_string(), "post_install".to_string()],
            dummy_test,
        )
    }

    fn assert_error() -> OdooError {
        OdooError::validation("assertListsEqual: [1, 2] != [1, 3]")
    }

    /// A logger that accepts everything and prints nothing, so the
    /// `log_enabled!` gates of the framework (stats recording, `log_stats`)
    /// behave like with an enabled backend.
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

    #[test]
    fn test_stat_add() {
        let stat = Stat::new(1.5, 2) + Stat::new(2.25, 3);
        assert_eq!(stat, Stat::new(3.75, 5));
        // the defaultdict default: `Stat()`
        assert_eq!(Stat::default(), Stat::new(0.0, 0));
    }

    #[test]
    fn test_result_counters() {
        let mut result = OdooTestResult::new(None);
        assert!(result.wasSuccessful());
        assert_eq!(result.py_repr(), "<odoo.tests.result.OdooTestResult run=0 errors=0 failures=0>");

        result.startTest(&entry("test_a"));
        assert_eq!(result.tests_run, 1);
        result.addError(&entry("test_a"), &assert_error());
        assert_eq!(result.errors_count(), 1);
        assert!(!result.wasSuccessful());

        result.startTest(&entry("test_b"));
        result.addFailure(&entry("test_b"), &assert_error());
        assert_eq!(result.failures_count(), 1);

        result.addSkip(&entry("test_c"), "not ready yet");
        assert_eq!(result.skipped, 1);
        // the runner calls startTest on a skipped test too
        result.startTest(&entry("test_c"));

        result.addSuccess(&entry("test_d"));
        assert_eq!(result.total_errors_count(), 2);
        assert_eq!(result.to_string(), "1 failed, 1 error(s) of 3 tests");

        // the recorded messages are `(test_id, str(err))` — the message only
        let test_id = entry("test_a").id();
        let (id, message) = result.errors.iter().next().expect("one error");
        assert_eq!(id, &test_id);
        assert_eq!(message, "assertListsEqual: [1, 2] != [1, 3]");
    }

    #[test]
    fn test_update_merges() {
        let mut result = OdooTestResult::new(None);
        result.startTest(&entry("test_a"));
        result.addFailure(&entry("test_a"), &assert_error());

        let mut other = OdooTestResult::new(None);
        other.startTest(&entry("test_b"));
        other.addError(&entry("test_b"), &assert_error());
        other.addSkip(&entry("test_c"), "skipped");
        other.stats.insert(entry("test_b").id(), Stat::new(1.0, 4));

        result.update(other);
        assert_eq!(result.tests_run, 2);
        assert_eq!(result.skipped, 1);
        assert_eq!(result.failures_count(), 1);
        assert_eq!(result.errors_count(), 1);
        assert_eq!(result.total_errors_count(), 2);
        assert!(result.stats.contains_key(&entry("test_b").id()));
    }

    #[test]
    fn test_global_report() {
        let global = Arc::new(Mutex::new(OdooTestResult::new(None)));
        // shouldStop starts as the global report's
        let result = OdooTestResult::new(Some(global.clone()));
        assert!(!result.should_stop);

        global.lock().expect("test result mutex").should_stop = true;
        let result = OdooTestResult::new(Some(global.clone()));
        assert!(result.should_stop);
        global.lock().expect("test result mutex").should_stop = false;

        // total_errors_count includes the global report's
        let mut result = OdooTestResult::new(Some(global.clone()));
        result.addError(&entry("test_a"), &assert_error());
        {
            let mut global = global.lock().expect("test result mutex");
            global.addFailure(&entry("test_g"), &assert_error());
        }
        assert_eq!(result.total_errors_count(), 2);

        // reaching the limit stops the global report
        result._check_should_stop_with(2);
        assert!(result.should_stop);
        assert!(global.lock().expect("test result mutex").should_stop);

        // without a global report, the result itself is stopped
        let mut result = OdooTestResult::new(None);
        result._check_should_stop_with(1);
        assert!(result.should_stop);
    }

    #[test]
    fn test_stop_test_records_stats() {
        // the stats are recorded only when the stats logger is enabled for INFO
        install_test_logger();
        let mut result = OdooTestResult::new(None);
        let test = entry("test_a");
        result.startTest(&test);
        result.stopTest(&test);
        // no database: no queries, and the stat is recorded under the test id
        let stat = result.stats.get(&test.id()).expect("stat recorded");
        assert_eq!(stat.queries, 0);
        assert!(stat.time >= 0.0);
    }

    #[test]
    fn test_soft_fail() {
        let mut result = OdooTestResult::new(None);
        // `with result.soft_fail(): <body>` becomes the enter/exit pair
        result.soft_fail_enter();
        result.startTest(&entry("test_a"));
        result.addError(&entry("test_a"), &assert_error());
        // inside soft_fail, errors only mark had_failure
        assert!(result.had_failure);
        assert_eq!(result.errors_count(), 0);
        // the `finally` resets both flags
        result.soft_fail_exit();
        assert!(!result.soft_fail);
        assert!(!result.had_failure);
    }

    #[test]
    fn test_stats_tree() {
        let mut result = OdooTestResult::new(None);
        result.stats.insert("odoo.addons.sale.tests.test_sale.TestFoo.test_a".to_string(), Stat::new(1.0, 2));
        result.stats.insert("odoo.addons.sale.tests.test_sale.TestFoo.test_b".to_string(), Stat::new(2.0, 3));
        result.stats.insert("odoo.addons.mail.tests.test_mail.TestBar.test_c".to_string(), Stat::new(3.0, 4));
        result.stats.insert("odoo.upgrade.sale.some.weird.path".to_string(), Stat::new(9.0, 9));

        let (tree, counts) = result._stats_tree(false);
        assert_eq!(tree.len(), 2, "the weird upgrade path is ignored");
        assert_eq!(tree.get("sale"), Some(&Stat::new(3.0, 5)));
        assert_eq!(tree.get("mail"), Some(&Stat::new(3.0, 4)));
        assert_eq!(counts.get("sale").copied(), Some(2));
        assert_eq!(counts.get("mail").copied(), Some(1));

        // with details, the class and method levels are added (`class` is the
        // greedy group of the regex, like in Python: `test_sale.TestFoo`)
        let (tree, _) = result._stats_tree(true);
        assert_eq!(tree.get("sale.test_sale.TestFoo"), Some(&Stat::new(3.0, 5)));
        assert_eq!(tree.get("sale.test_sale.TestFoo.test_a"), Some(&Stat::new(1.0, 2)));
    }

    #[test]
    fn test_collect_stats() {
        let mut result = OdooTestResult::new(None);
        // `with result.collectStats(test_id): <body>` becomes the enter/exit pair
        let started = result.collect_stats_enter();
        result.tests_run += 1;
        result.collect_stats_exit("odoo.tests.result.setUpClass", started);
        let recorded = result.stats.get("odoo.tests.result.setUpClass").expect("stat recorded");
        assert_eq!(recorded.queries, 0);
        assert!(recorded.time >= 0.0);
        assert_eq!(result.tests_run, 1);
    }

    #[test]
    fn test_test_id_regex() {
        // `class` is the greedy group: everything between `.tests.` and the
        // last component, exactly like the Python regex
        for (id, module, class, method) in [
            ("odoo.addons.sale.tests.test_sale.TestFoo.test_a", "sale", "test_sale.TestFoo", "test_a"),
            ("odoo.addons.web.tests.test_js.WebSuite.test_assets", "web", "test_js.WebSuite", "test_assets"),
        ] {
            let r = TEST_ID_RE.captures(id).unwrap();
            assert_eq!(&r["module"], module);
            assert_eq!(&r["class"], class);
            assert_eq!(&r["method"], method);
        }
        // upgrade has tests at weird paths, they don't match
        assert!(TEST_ID_RE.captures("odoo.upgrade.sale.tests.test_x").is_none());
        assert!(TEST_ID_RE.captures("not.an.addons.test").is_none());
    }
}
