//! Port of `odoo/tests/loader.py` (unit: tests-core).
//!
//! Python discovers tests by importing `odoo.addons.<module>.tests` and
//! reflecting on its `TestCase` subclasses (`get_test_modules`,
//! `_get_tests_modules`, `get_module_test_cases`). The Rust port replaces
//! that import machinery with a convention, the same idea as
//! `odoo_orm::addon::AddonDef::models`:
//!
//! > an addon crate exports its tests as
//! > `pub fn tests() -> Vec<crate::suite::TestEntry>`,
//! >
//! > and the caller of [`make_suite`] passes `&[(addon_name, tests)]` — one
//! > pair per module it wants tests from.
//!
//! `_get_upgrade_test_modules` (the `odoo.upgrade.<module>` /
//! `migrations` / `upgrades` packages, discovered as files and exec'd at run
//! time) has no equivalent in the port yet: migration crates don't exist
//! (see the status file, "For the integrator").

use std::sync::{Arc, Mutex};

use odoo::config;
use odoo::prelude::*;

use crate::result::OdooTestResult;
use crate::suite::{OdooSuite, SuiteItem, TestEntry};
use crate::tag_selector::TagsSelector;

/// `loader.make_suite(module_names, position='at_install')`: create a test
/// suite with all the tests in the specified modules, filtered by the
/// provided ``position`` and the current test tags.
///
/// :param module_names: modules to load tests from
/// :param addons: `&[(addon_name, tests)]` — the `tests()` export of every
///     addon crate (see the module documentation)
/// :param position: "at_install" or "post_install"
pub fn make_suite(module_names: &[String], addons: &[(String, Vec<TestEntry>)], position: &str) -> OdooSuite {
    make_suite_from(module_names, addons, position, &config::config().test_tags)
}

/// [`make_suite`] with the `test_tags` config value as an explicit parameter
/// (the Python reads `tools.config['test_tags']`; the parameter keeps the
/// selection testable without mutating the process-wide configuration).
pub fn make_suite_from(
    module_names: &[String],
    addons: &[(String, Vec<TestEntry>)],
    position: &str,
    test_tags: &str,
) -> OdooSuite {
    let available_modules = if position == "post_install" {
        Some(module_names.to_vec())
    } else {
        None
    };
    let config_tags = TagsSelector::new(test_tags, available_modules.as_deref());
    let position_tag = TagsSelector::new(position, available_modules.as_deref());
    let mut tests = Vec::new();
    for module_name in module_names {
        for (addon_name, module_tests) in addons {
            if addon_name != module_name {
                continue;
            }
            for test in module_tests {
                let mut test = test.clone();
                if position_tag.check(&mut test) && config_tags.check(&mut test) {
                    tests.push(test);
                }
            }
        }
    }
    tests.sort_by_key(|t| t.sequence);
    let mut suite = OdooSuite::new();
    for test in tests {
        suite.addTest(SuiteItem::Test(test));
    }
    suite
}

/// `loader.run_suite(suite, global_report=None)`: run the suite on a fresh
/// result and return it.
pub async fn run_suite(
    suite: &OdooSuite,
    global_report: Option<Arc<Mutex<OdooTestResult>>>,
) -> OdooResult<OdooTestResult> {
    let mut results = OdooTestResult::new(global_report);
    suite.run(&mut results).await?;
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::suite::{BoxFuture, TestContext};

    fn dummy_test(_ctx: &mut dyn TestContext) -> BoxFuture<'_, OdooResult<()>> {
        Box::pin(async { Ok(()) })
    }

    fn entry(
        module: &'static str,
        class_name: &'static str,
        name: &'static str,
        tags: &[&str],
        sequence: i64,
    ) -> TestEntry {
        let mut test = TestEntry::new(
            class_name,
            name,
            module,
            "odoo.addons.test_tests.tests.test_tests_tags",
            tags.iter().map(|t| t.to_string()).collect(),
            dummy_test,
        );
        test.sequence = sequence;
        test
    }

    fn addons() -> Vec<(String, Vec<TestEntry>)> {
        vec![
            (
                "sale".to_string(),
                vec![
                    entry("sale", "TestSale", "test_at_install_b", &["standard", "at_install"], 20),
                    entry("sale", "TestSale", "test_post_install", &["standard", "post_install"], 10),
                    entry("sale", "TestSale", "test_at_install_a", &["standard", "at_install"], 5),
                ],
            ),
            (
                "mail".to_string(),
                vec![entry("mail", "TestMail", "test_post_install", &["standard", "post_install"], 7)],
            ),
        ]
    }

    fn names(suite: &OdooSuite) -> Vec<&'static str> {
        suite
            .iter()
            .filter_map(|item| match item {
                SuiteItem::Test(test) => Some(test.name),
                SuiteItem::Suite(_) => None,
            })
            .collect()
    }

    #[test]
    fn test_make_suite_at_install() {
        // at_install keeps only the at_install tests, sorted by test_sequence
        let suite = make_suite_from(
            &["sale".to_string(), "mail".to_string()],
            &addons(),
            "at_install",
            "+standard",
        );
        assert_eq!(names(&suite), ["test_at_install_a", "test_at_install_b"]);
    }

    #[test]
    fn test_make_suite_post_install() {
        // post_install passes the module names as available modules and keeps
        // only the post_install tests, sorted by test_sequence
        let suite = make_suite_from(
            &["sale".to_string(), "mail".to_string()],
            &addons(),
            "post_install",
            "+standard",
        );
        assert_eq!(names(&suite), ["test_post_install", "test_post_install"]);
        // mail's sequence (7) sorts before sale's (10)
        let modules: Vec<&'static str> = suite
            .iter()
            .filter_map(|item| match item {
                SuiteItem::Test(test) => Some(test.module),
                SuiteItem::Suite(_) => None,
            })
            .collect();
        assert_eq!(modules, ["mail", "sale"]);
    }

    #[test]
    fn test_make_suite_module_filter() {
        // only the tests of the requested modules enter the suite
        let suite = make_suite_from(&["mail".to_string()], &addons(), "at_install", "+standard");
        assert_eq!(names(&suite), Vec::<&'static str>::new(), "mail has no at_install test");

        let suite = make_suite_from(&["sale".to_string()], &addons(), "at_install", "+standard");
        assert_eq!(names(&suite), ["test_at_install_a", "test_at_install_b"]);
    }

    #[test]
    fn test_make_suite_config_tags() {
        // an empty --test-tags selects nothing, like the Python
        let suite = make_suite_from(&["sale".to_string()], &addons(), "at_install", "");
        assert!(suite.is_empty());

        // an explicit tag selects the matching tests
        let suite = make_suite_from(&["sale".to_string()], &addons(), "at_install", "-standard");
        assert!(suite.is_empty());
    }
}
