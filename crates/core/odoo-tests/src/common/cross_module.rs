//! Port of `odoo/tests/common.py` L1187-1197 (unit: tests-common):
//! `CrossModule`, the TestCase marker for tests running against several
//! modules (`test_standalone`-style, read by the tag selector).
//!
//! The `_cross_module` flag and the `_test_modules` list Python keeps on the
//! class are the `cross_module` / `test_modules` fields of the
//! [`crate::suite::TestEntry`]; the ported `CrossModule` carries the two
//! method overrides on top of the composed [`crate::case::TestCase`].

// The unittest API keeps its camelCase names (`_callTestMethod`, ...), like
// case.rs and result.rs.
#![allow(non_snake_case)]

use crate::case::{ClassKey, TestCase};
use crate::suite::TestContext;

/// `CrossModule` (common.py:1187).
///
/// `_cross_module = True` and `_test_modules = []` — the port keeps them on
/// the [`crate::suite::TestEntry`] (`cross_module: bool`,
/// `test_modules: Vec<String>`), which is what the tag selector and the
/// suite read; this struct carries the method overrides.
pub struct CrossModule {
    /// the inherited `unittest.TestCase` machinery (Python: `case.TestCase`).
    pub case: TestCase,
}

impl CrossModule {
    /// Wrap a TestCase as a cross-module test (`CrossModule(methodName)`).
    pub fn from_case(case: TestCase) -> CrossModule {
        CrossModule { case }
    }

    /// `CrossModule._callTestMethod(method)` (common.py:1191): call the test
    /// method with the test modules — `method(self._test_modules)`.
    ///
    /// The port's test bodies are [`crate::suite::TestFn`]s that receive the
    /// `&mut dyn TestContext`; the modules reach them through
    /// [`TestContext::test_modules`] — that call is the
    /// `_callTestMethod` indirection hook here.
    pub fn _callTestMethod(&self) -> Vec<String> {
        self.case.test_modules().to_vec()
    }

    /// `CrossModule._get_canonical_tags_params(log=None)` (common.py:1194):
    /// the canonical-tag parameters with `module = None` — a cross-module
    /// test belongs to no single module.
    pub fn _get_canonical_tags_params(
        &self,
        _log: Option<&str>,
    ) -> (Option<String>, String, String, Option<String>) {
        // `result = super()._get_canonical_tags_params(log)` — the base
        // computation of case.rs (`_get_canonical_tags_params` is private
        // there), spelled out: the module path stripped of its
        // `odoo.addons.` / `odoo.upgrade.` prefix and dotted into a path.
        let mut module = self.case.module_path().to_string();
        for prefix in ["odoo.addons.", "odoo.upgrade."] {
            if let Some(stripped) = module.strip_prefix(prefix) {
                module = stripped.to_string();
            }
        }
        let _ = format!("{}.py", module.replace('.', "/")); // replaced by None below
        // `result['module'] = None`
        (None, self.case.class_name().to_string(), self.case.test_method_name.to_string(), None)
    }

    /// `get_canonical_tag(log=None)` with `module = None`: no `/module` part.
    pub fn get_canonical_tag(&self, log: Option<&str>) -> String {
        let (module, test_class, test_method, params) = self._get_canonical_tags_params(log);
        TestCase::_make_canonical_tag(
            "",
            module.as_deref(),
            Some(test_class.as_str()),
            Some(test_method.as_str()),
            params.as_deref(),
        )
    }

    /// The class identity of the composed TestCase (`type(self)`), for the
    /// class-level hooks.
    pub fn class_key(&self) -> Option<ClassKey> {
        self.case.class_
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo::sql_db::Cursor;
    use odoo_orm::environments::Environment;
    use odoo_orm::registry::Registry;
    use std::sync::Arc;

    fn cross_module() -> CrossModule {
        let registry = Arc::new(Registry::init("test_db", Vec::new()));
        let env = Environment::detached(registry.clone());
        let cr = Cursor::detached("test_db");
        let mut case = TestCase::new(
            "test_all_modules",
            Some(("odoo.addons.test_tests.tests.test_cross", "CrossCase")),
            registry,
            cr,
            env,
        );
        // `_test_modules = ['module_a', 'module_b']` — the tag selector
        // writes them on the entry / case
        case.test_modules = vec!["module_a".to_string(), "module_b".to_string()];
        CrossModule::from_case(case)
    }

    #[test]
    fn test_call_test_method_passes_the_modules() {
        let cross = cross_module();
        // `method(self._test_modules)` — the modules the body sees
        assert_eq!(cross._callTestMethod(), vec!["module_a", "module_b"]);
    }

    #[test]
    fn test_canonical_tag_has_no_module() {
        let cross = cross_module();
        // the base tag is `/<module path>.py:Class.method`; the cross-module
        // override sets `module = None`, so the `/...` part is gone
        assert_eq!(
            cross.get_canonical_tag(None),
            ":CrossCase.test_all_modules"
        );
        // the base TestCase tag, for comparison
        assert_eq!(
            cross.case.get_canonical_tag(None),
            "/test_tests/tests/test_cross.py:CrossCase.test_all_modules"
        );
    }

    #[test]
    fn test_class_key() {
        let cross = cross_module();
        assert_eq!(
            cross.class_key(),
            Some(("odoo.addons.test_tests.tests.test_cross", "CrossCase"))
        );
    }
}
