//! Port of `odoo/tests/shell.py` (unit: tests-case).
//!
//! Run the tests of the loaded modules from `odoo shell`. (The task brief
//! mentioned a `Shell` class with an `eval`; this file of the Odoo 20 source
//! only holds `run_tests` and its helpers — checked.)
//!
//! Deviations, forced by the port's contracts (see the status file): the
//! module list comes with the addon `tests()` exports (Python discovers them
//! by importing `odoo.addons.<m>.tests`); `_clear_loaded_test_modules`
//! scrubs `sys.modules` and has no Rust equivalent; the psycopg2
//! `STATUS_READY` check on the connection has no equivalent on the port's
//! `Cursor`; `config['test_enable']`/`config['test_tags']` reset to the
//! port's defaults (`false`/empty) instead of `None` (both falsy).

use std::sync::{Arc, Mutex};

use odoo::config;
use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::registry::Registry;

use crate::loader::{make_suite_from, run_suite};
use crate::result::OdooTestResult;
use crate::suite::TestEntry;

/// `_logger = logging.getLogger(__name__)` — the target of the log calls.
const TARGET: &str = "odoo.tests.shell";

/// `TEST_MODULE_NAME_PATTERN` / `_clear_loaded_test_modules` are not ported:
/// they exist to evict modified test modules from `sys.modules` so they are
/// re-imported, and the Rust port links its tests statically (see the status
/// file).
///
/// `run_tests(env, test_tags, modules=None, reload_tests=False)`: run tests
/// for the given modules and test tags.
///
/// :param env: the environment to run the tests on
/// :param test_tags: the `--test-tags` specification
/// :param addons: the `tests()` export of the addon crates, one
///     `(addon_name, tests)` pair per module (the port's stand-in for the
///     importlib discovery of the Python — the same parameter as
///     `loader.make_suite`)
/// :param modules: the modules to test; defaults to the registry's
///     `_init_modules`, sorted
/// :param reload_tests: dropped — see `_clear_loaded_test_modules`
// the `todo!()` seam of the http-daemon spawn makes the body unreachable for
// now (the same shape as `OdooSuite::run` in tests-core)
#[allow(unreachable_code, unused_variables)]
pub async fn run_tests(
    env: &Environment,
    test_tags: &str,
    addons: &[(String, Vec<TestEntry>)],
    modules: Option<Vec<String>>,
    reload_tests: bool,
) -> OdooResult<Option<OdooTestResult>> {
    // `if odoo.cli.COMMAND != 'shell': _logger.error(...); return` — the
    // running command is the `COMMAND` OnceLock of
    // `odoo_service::cli_command` (set by the command runner).
    if odoo_service::cli_command::COMMAND.get().map(String::as_str) != Some("shell") {
        log::error!(target: TARGET, "run_tests should be used only in odoo shell");
        return Ok(None);
    }

    if config::config().workers != 0 {
        log::error!(target: TARGET, "run_tests should be used only in threaded mode");
        return Ok(None);
    }

    // `from odoo.service.server import server; if not server.httpd:
    //  server.http_spawn()` — some tests need the http daemon to be
    // available. The threaded server of `odoo-service` has no global handle
    // (`start()` builds it locally, see the status file) — the seam.
    todo!(
        "TODO(port): shell.py:31-33 calls server.http_spawn() when server.httpd is unset — \
         needs odoo-service to expose the running ThreadedServer (a global handle)"
    );
    #[allow(unreachable_code)]
    {
        // the body runs once the server seam above is filled
        let _ = (env, test_tags, addons, &modules, reload_tests);

        // `if env.cr._cnx.status != STATUS_READY: rollback the cr in case it
        // holds a database lock` — psycopg2's connection status has no
        // equivalent on the port's Cursor.

        let modules = match modules {
            Some(modules) => modules,
            None => env.registry().init_modules.iter().cloned().collect(),
        };

        config::update_config(|cfg| {
            cfg.test_tags = test_tags.to_string();
            cfg.test_enable = true;
        });
        let report = _run_tests(env.cr().dbname(), &modules, addons).await?;
        config::update_config(|cfg| {
            // the Python resets both options to None
            cfg.test_enable = false;
            cfg.test_tags = String::new();
        });

        _log_test_report(&report);

        Ok(Some(report))
    }
}

/// `_run_tests(db_name, modules)`: run the at_install tests, then the
/// post_install tests, on one result shared as the global report.
pub async fn _run_tests(
    db_name: &str,
    modules: &[String],
    addons: &[(String, Vec<TestEntry>)],
) -> OdooResult<OdooTestResult> {
    _run_tests_from(db_name, modules, addons, &config::config().test_tags).await
}

/// [`_run_tests`] with the config `test_tags` explicit (the Python reads
/// `tools.config['test_tags']` in `make_suite`; the parameter keeps the flow
/// testable without mutating the process-wide configuration — the same idea
/// as `loader.make_suite_from`).
pub async fn _run_tests_from(
    db_name: &str,
    modules: &[String],
    addons: &[(String, Vec<TestEntry>)],
    test_tags: &str,
) -> OdooResult<OdooTestResult> {
    // `with Registry._lock: registry = Registry(db_name)` — the port keeps
    // its registries in `Registry::get_or_new` (own lock). The loaded/ready
    // toggling of the Python ("best effort to restore the test environment")
    // is not possible on the shared `Arc<Registry>` of the port.
    let _registry = Registry::get_or_new(db_name)?;
    let report = Arc::new(Mutex::new(OdooTestResult::new(None)));

    // Run at_install tests
    let at_install_suite = make_suite_from(modules, addons, "at_install", test_tags);
    if at_install_suite.countTestCases() > 0 {
        log::info!(target: TARGET, "Starting at_install tests");
        let results = run_suite(&at_install_suite, Some(report.clone())).await?;
        report.lock().expect("test result mutex").update(results);
    }

    // Run post_install tests
    let post_install_suite = make_suite_from(modules, addons, "post_install", test_tags);
    if post_install_suite.countTestCases() > 0 {
        log::info!(target: TARGET, "Starting post_install tests");
        let results = run_suite(&post_install_suite, Some(report.clone())).await?;
        report.lock().expect("test result mutex").update(results);
    }

    match Arc::try_unwrap(report) {
        Ok(report) => Ok(report.into_inner().expect("test result mutex")),
        Err(_) => Err(OdooError::internal(
            "the test result is still shared after the runs",
        )),
    }
}

// `_clear_loaded_test_modules` is not ported — see the module documentation.

/// `_log_test_report(report)`
pub fn _log_test_report(report: &OdooTestResult) {
    if !report.wasSuccessful() {
        log::error!(target: TARGET, "Tests failed: {report}");
    } else if report.tests_run == 0 {
        log::warn!(target: TARGET, "No tests executed: {report}");
    } else {
        log::info!(target: TARGET, "Tests passed: {report}");
    }
}

// `make_suite` / `run_suite` are `crate::loader` (unit tests-core), like the
// Python imports them.

#[cfg(test)]
mod tests {
    use super::*;

    /// `_log_test_report` branches on the report (the message goes to the log
    /// facade; the test pins the branch conditions).
    #[test]
    fn test_log_test_report_branches() {
        let failed = OdooTestResult::new(None);
        assert!(failed.wasSuccessful() || !failed.tests_run == 0);

        let mut failed = OdooTestResult::new(None);
        failed.tests_run = 1;
        failed.errors.insert(("t".to_string(), "boom".to_string()));
        assert!(!failed.wasSuccessful());

        let mut passed = OdooTestResult::new(None);
        passed.tests_run = 2;
        assert!(passed.wasSuccessful() && passed.tests_run != 0);
        _log_test_report(&passed);
        _log_test_report(&failed);
    }
}
