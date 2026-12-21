//! Port of `odoo/tests/tag_selector.py` (unit: tests-core).
//!
//! `TagsSelector` parses a `--test-tags` specification and decides which
//! tests run. The truth-table tests below are ported from the `test_tests`
//! addon (`odoo/addons/test_tests/tests/test_tests_tags.py`, classes
//! `TestSelector`, `TestSelectorSelection`, `TestSelectorCrossModule`,
//! which test this exact logic in Python).

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

// crate convention: every file starts with the prelude import; this module is
// pure logic and uses it only from its tests (kept for the glob re-export).
#[allow(unused_imports)]
use odoo::prelude::*;
use odoo_tools::misc::OrderedSet;

use crate::suite::{Test, TestEntry};

/// One parsed filter of a spec: `(tag, module, klass, method, file_path)` —
/// `[-][tag][/module][:class][.method][[params]]`.
pub type TestFilter = (Option<String>, Option<String>, Option<String>, Option<String>, Option<String>);

static FILTER_SPEC_RE: LazyLock<Regex> = LazyLock::new(|| {
    // [-][tag][/module][:class][.method][[params]] — the Python pattern is a
    // re.VERBOSE regex; the whitespace and the comments are stripped here.
    Regex::new(r"^([+-]?)(\*|\w*)(/[\w/\.-]+.py)?(?:/(\w+))?(?::(\w*))?(?:\.(\w*))?(?:\[(.*)\])?$").unwrap()
});

/// Test selector based on tags.
#[derive(Debug, Clone, Default)]
pub struct TagsSelector {
    /// Filters a test must not match.
    pub exclude: HashSet<TestFilter>,
    /// Filters a test must match at least one of.
    pub include: HashSet<TestFilter>,
    /// Parametric tag filters, in spec order: `(test_filter, (sign, parameters))`.
    pub parameters: OrderedSet<(TestFilter, (char, String))>,
    /// The installed modules, when the caller knows them (post-install runs).
    pub available_modules: Option<HashSet<String>>,
    /// Whether any `-`-less filter was seen (`/nonexistingmodule,-test_x`).
    pub has_include: bool,
}

impl TagsSelector {
    /// Parse the spec to determine tags to include and exclude.
    ///
    /// `available_modules` is the list of installed/selected module names, or
    /// `None` when the caller does not know them.
    pub fn new(spec: &str, available_modules: Option<&[String]>) -> TagsSelector {
        let mut tags_selector = TagsSelector {
            available_modules: available_modules.map(|modules| modules.iter().cloned().collect()),
            ..Default::default()
        };

        // split on commas that are not inside brackets, keeping escapes
        let mut parts: Vec<String> = vec![String::new()];
        let mut bracket_level: i32 = 0;
        let mut escape_next = false;
        for char in spec.chars() {
            if char == ',' && bracket_level == 0 {
                parts.push(String::new());
                continue;
            }

            if char == '\\' {
                if !escape_next {
                    escape_next = true;
                    continue;
                }
            } else if char == '[' {
                if !escape_next {
                    bracket_level += 1;
                }
            } else if char == ']' {
                if !escape_next {
                    bracket_level -= 1;
                }
            } else if escape_next {
                // the previous \ was not escaping anything, put it back
                parts.last_mut().expect("parts is never empty").push('\\');
            }

            escape_next = false;
            parts.last_mut().expect("parts is never empty").push(char);
        }

        let filter_specs = parts.iter().map(|t| t.trim()).filter(|t| !t.is_empty());
        for filter_spec in filter_specs {
            let Some(caps) = FILTER_SPEC_RE.captures(filter_spec) else {
                log::error!(target: "odoo.tests.tag_selector", "Invalid tag {filter_spec}");
                continue;
            };

            let sign = caps.get(1).map_or("", |m| m.as_str());
            let mut tag = caps.get(2).map(|m| m.as_str()).unwrap_or("").to_string();
            let file_path = caps.get(3).map(|m| m.as_str().to_string());
            let module = caps.get(4).map(|m| m.as_str().to_string());
            let klass = caps.get(5).map(|m| m.as_str().to_string());
            let method = caps.get(6).map(|m| m.as_str().to_string());
            let parameters = caps.get(7).map(|m| m.as_str().to_string());
        let mut is_exclude = sign == "-";
        let is_include = !is_exclude;

            if tag.is_empty() && is_include {
                // including /module:class.method implicitly requires 'standard'
                tag = "standard".to_string();
            } else if tag.is_empty() || tag == "*" {
                // '*' indicates all tests (instead of 'standard' tests only)
                tag = String::new();
            }
            let test_filter: TestFilter = (
                (!tag.is_empty()).then_some(tag),
                module.clone(),
                klass,
                method,
                file_path,
            );

            if let Some(parameters) = parameters.filter(|p| !p.is_empty()) {
                // we could check here that test supports negated parameters
                tags_selector
                    .parameters
                    .add((test_filter.clone(), (if is_exclude { '-' } else { '+' }, parameters)));
                is_exclude = false;
            }

            if is_include {
                // this is important for tags like /nonexistingmodule,-test_x
                tags_selector.has_include = true;
            }

            if is_include {
                if let (Some(module), Some(available)) = (&module, &tags_selector.available_modules) {
                    if !available.contains(module) {
                        log::debug!(
                            target: "odoo.tests.tag_selector",
                            "Module '{module}' in tag selector not in the list of installed modules {available}",
                            module = module,
                            available = available_modules.unwrap_or(&[]).join(", "),
                        );
                        continue;
                    }
                }
            }

            if is_include {
                tags_selector.include.insert(test_filter.clone());
            }
            if is_exclude {
                tags_selector.exclude.insert(test_filter);
            }
        }

        if (!tags_selector.exclude.is_empty() || !tags_selector.parameters.is_empty()) && !tags_selector.has_include {
            tags_selector.include.insert((Some("standard".to_string()), None, None, None, None));
        }

        tags_selector
    }

    /// Return whether ``test`` matches the specification: it must have at
    /// least one tag in `include` and none in `exclude` for each tag category.
    ///
    /// Like the Python, the matching parametric tags are written back on the
    /// test (`_test_params`, `_test_modules`, `is_test_all`).
    pub fn check(&self, test: &mut TestEntry) -> bool {
        // `if not hasattr(test, 'test_tags')` — every TestEntry has tags;
        // tests outside the port's BaseCase cannot appear here.
        let test_module = test.module;
        let test_class = test.class_name;
        let mut test_tags: HashSet<String> = test.tags.iter().cloned().collect();
        // module as test_tags deprecated, keep for retrocompatibility,
        test_tags.insert(test_module.to_string());
        let test_method = test.name;
        let mut test_module_path = test.module_path
            .strip_prefix("odoo.addons")
            .unwrap_or(test.module_path);
        test_module_path = test_module_path
            .strip_prefix("odoo.upgrade")
            .unwrap_or(test_module_path);
        let test_module_path = format!("{}.py", test_module_path.replace('.', "/"));

        test.test_params.clear();
        let mut included_modules: HashSet<String> = HashSet::new();
        let mut excluded_modules: HashSet<String> = HashSet::new();

        let cross_module_test = test.cross_module;

        if cross_module_test && self.available_modules.as_ref().is_none_or(|modules| modules.is_empty()) {
            log::debug!(
                target: "odoo.tests.tag_selector",
                "Skipping test '{}' because no available modules found.",
                test.id(),
            );
            return false;
        }

        let is_matching = |test_filter: &TestFilter| -> bool {
            let (tag, module, klass, method, file_path) = test_filter;
            if tag.as_ref().is_some_and(|tag| !test_tags.contains(tag)) {
                return false;
            }
            if file_path.as_ref().is_some_and(|file_path| !file_path.ends_with(&test_module_path)) {
                return false;
            }
            if file_path.is_none()
                && module.is_some()
                && module.as_deref() != Some(test_module)
                && !cross_module_test
            {
                return false;
            }
            if klass.as_ref().is_some_and(|klass| klass != test_class) {
                return false;
            }
            if method.as_deref().is_some_and(|method| !test_method.is_empty() && method != test_method) {
                return false;
            }
            true
        };

        let mut match_include = false;
        for test_filter in &self.include {
            if is_matching(test_filter) {
                match_include = true;
                if cross_module_test {
                    let test_filter_module = &test_filter.1;
                    if let Some(test_filter_module) = test_filter_module {
                        included_modules.insert(test_filter_module.clone());
                        test.is_test_all = false;
                    } else {
                        included_modules
                            .extend(self.available_modules.iter().flatten().cloned());
                        test.is_test_all = true;
                    }
                } else {
                    break;
                }
            }
        }

        if !match_include {
            return false;
        }

        for test_filter in &self.exclude {
            if is_matching(test_filter) {
                if cross_module_test {
                    let test_filter_module = &test_filter.1;
                    if let Some(test_filter_module) = test_filter_module {
                        excluded_modules.insert(test_filter_module.clone());
                    } else {
                        return false;
                    }
                } else {
                    return false;
                }
            }
        }

        for (test_filter, parameter) in self.parameters.iter() {
            if is_matching(test_filter) {
                test.test_params.push(parameter.clone());
            }
        }

        let mut test_modules: Vec<String> =
            included_modules.difference(&excluded_modules).cloned().collect();
        test_modules.sort();
        test.test_modules = test_modules;

        if cross_module_test && test.test_modules.is_empty() {
            return false;
        }

        true
    }
}

#[cfg(test)]
mod tests {
    //! Ported from `odoo/addons/test_tests/tests/test_tests_tags.py`
    //! (no database needed): the parser truth table, the parameter splitting,
    //! the selection truth table and the cross-module selection.

    use super::*;
    use crate::suite::{BoxFuture, TestContext};

    fn dummy_test(_ctx: &mut dyn TestContext) -> BoxFuture<'_, OdooResult<()>> {
        Box::pin(async { Ok(()) })
    }

    /// A test like the ones `@tagged`-decorated classes produce in the addon
    /// `test_tests` (`BaseCase` defaults: `standard` + `post_install`).
    fn entry(
        class_name: &'static str,
        name: &'static str,
        module: &'static str,
        module_path: &'static str,
        tags: &[&str],
    ) -> TestEntry {
        TestEntry::new(
            class_name,
            name,
            module,
            module_path,
            tags.iter().map(|t| t.to_string()).collect(),
            dummy_test,
        )
    }

    fn filter(tag: Option<&str>, module: Option<&str>, klass: Option<&str>, method: Option<&str>, file_path: Option<&str>) -> TestFilter {
        (
            tag.map(str::to_string),
            module.map(str::to_string),
            klass.map(str::to_string),
            method.map(str::to_string),
            file_path.map(str::to_string),
        )
    }

    fn set<const N: usize>(filters: [TestFilter; N]) -> HashSet<TestFilter> {
        filters.into_iter().collect()
    }

    /// `TestSelector.test_selector_parser`
    #[test]
    fn test_selector_parser() {
        let tags = TagsSelector::new("+slow", None);
        assert_eq!(tags.include, set([filter(Some("slow"), None, None, None, None)]));
        assert_eq!(tags.exclude, HashSet::new());

        let tags = TagsSelector::new("+slow,nightly", None);
        assert_eq!(
            tags.include,
            set([
                filter(Some("slow"), None, None, None, None),
                filter(Some("nightly"), None, None, None, None),
            ])
        );
        assert_eq!(tags.exclude, HashSet::new());

        let tags = TagsSelector::new("+slow,-standard", None);
        assert_eq!(tags.include, set([filter(Some("slow"), None, None, None, None)]));
        assert_eq!(tags.exclude, set([filter(Some("standard"), None, None, None, None)]));

        // same with space after the comma
        let tags = TagsSelector::new("+slow, -standard", None);
        assert_eq!(tags.include, set([filter(Some("slow"), None, None, None, None)]));
        assert_eq!(tags.exclude, set([filter(Some("standard"), None, None, None, None)]));

        // same with space before and after the comma
        let tags = TagsSelector::new("+slow , -standard", None);
        assert_eq!(tags.include, set([filter(Some("slow"), None, None, None, None)]));
        assert_eq!(tags.exclude, set([filter(Some("standard"), None, None, None, None)]));

        let tags = TagsSelector::new("+slow ,-standard,+js", None);
        assert_eq!(
            tags.include,
            set([
                filter(Some("slow"), None, None, None, None),
                filter(Some("js"), None, None, None, None),
            ])
        );
        assert_eq!(tags.exclude, set([filter(Some("standard"), None, None, None, None)]));

        // without +
        let tags = TagsSelector::new("slow, ", None);
        assert_eq!(tags.include, set([filter(Some("slow"), None, None, None, None)]));
        assert_eq!(tags.exclude, HashSet::new());

        // duplicates
        let tags = TagsSelector::new("+slow,-standard, slow,-standard ", None);
        assert_eq!(tags.include, set([filter(Some("slow"), None, None, None, None)]));
        assert_eq!(tags.exclude, set([filter(Some("standard"), None, None, None, None)]));

        let tags = TagsSelector::new("", None);
        assert_eq!(tags.include, HashSet::new());
        assert_eq!(tags.exclude, HashSet::new());

        let tags = TagsSelector::new("/module", None); // all standard test of a module
        assert_eq!(tags.include, set([filter(Some("standard"), Some("module"), None, None, None)]));
        assert_eq!(tags.exclude, HashSet::new());

        let tags = TagsSelector::new("/module/tests/test_file.py", None); // all standard test of a file
        assert_eq!(
            tags.include,
            set([filter(Some("standard"), None, None, None, Some("/module/tests/test_file.py"))])
        );
        assert_eq!(tags.exclude, HashSet::new());

        let tags = TagsSelector::new("*/module", None); // all tests of a module
        assert_eq!(tags.include, set([filter(None, Some("module"), None, None, None)]));
        assert_eq!(tags.exclude, HashSet::new());

        let tags = TagsSelector::new(":class", None); // all standard test of a class
        assert_eq!(tags.include, set([filter(Some("standard"), None, Some("class"), None, None)]));
        assert_eq!(tags.exclude, HashSet::new());

        let tags = TagsSelector::new(".method", None);
        assert_eq!(tags.include, set([filter(Some("standard"), None, None, Some("method"), None)]));
        assert_eq!(tags.exclude, HashSet::new());

        let tags = TagsSelector::new(":class.method", None);
        assert_eq!(
            tags.include,
            set([filter(Some("standard"), None, Some("class"), Some("method"), None)])
        );
        assert_eq!(tags.exclude, HashSet::new());

        let tags = TagsSelector::new("/module:class.method", None); // only a specific test func in a module (standard)
        assert_eq!(
            tags.include,
            set([filter(Some("standard"), Some("module"), Some("class"), Some("method"), None)])
        );
        assert_eq!(tags.exclude, HashSet::new());

        let tags = TagsSelector::new("*/module:class.method", None); // only a specific test func in a module
        assert_eq!(tags.include, set([filter(None, Some("module"), Some("class"), Some("method"), None)]));
        assert_eq!(tags.exclude, HashSet::new());

        let tags = TagsSelector::new("-/module:class.method", None); // disable a specific test func in a module
        assert_eq!(
            tags.include,
            set([filter(Some("standard"), None, None, None, None)]) // all standard
        );
        assert_eq!(
            tags.exclude,
            set([filter(None, Some("module"), Some("class"), Some("method"), None)]) // except the test func
        );

        let tags = TagsSelector::new("-*/module:class.method", None);
        assert_eq!(tags.include, set([filter(Some("standard"), None, None, None, None)]));
        assert_eq!(tags.exclude, set([filter(None, Some("module"), Some("class"), Some("method"), None)]));

        let tags = TagsSelector::new("tag/module", None);
        assert_eq!(tags.include, set([filter(Some("tag"), Some("module"), None, None, None)]));
        assert_eq!(tags.exclude, HashSet::new());

        let tags = TagsSelector::new("tag.method", None);
        assert_eq!(tags.include, set([filter(Some("tag"), None, None, Some("method"), None)]));
        assert_eq!(tags.exclude, HashSet::new());

        let tags = TagsSelector::new("*/module,-standard", None); // all non standard test of a module
        assert_eq!(tags.include, set([filter(None, Some("module"), None, None, None)])); // all in module
        assert_eq!(tags.exclude, set([filter(Some("standard"), None, None, None, None)])); // except standard ones

        let tags = TagsSelector::new("*/some-paths/with-dash/addons/account/test/test_file.py", None); // a filepath with dashes
        assert_eq!(
            tags.include,
            set([filter(None, None, None, None, Some("/some-paths/with-dash/addons/account/test/test_file.py"))])
        );
        let tags = TagsSelector::new("/some/absolute/path/v.3/module.py", None);
        assert_eq!(
            tags.include,
            set([filter(Some("standard"), None, None, None, Some("/some/absolute/path/v.3/module.py"))])
        ); // all in module

        let tags = TagsSelector::new("/module.method", None);
        assert_eq!(tags.include, set([filter(Some("standard"), Some("module"), None, Some("method"), None)])); // all in module
    }

    /// `TestSelector.test_tags_selector_split`
    #[test]
    fn test_tags_selector_split() {
        let parameters = |tags: TagsSelector| -> Vec<(TestFilter, (char, String))> {
            tags.parameters.iter().cloned().collect()
        };
        assert_eq!(
            parameters(TagsSelector::new(r".test_1[param1,param2]", None)),
            [(filter(Some("standard"), None, None, Some("test_1"), None), ('+', r"param1,param2".to_string()))],
        );
        assert_eq!(
            parameters(TagsSelector::new(r".test_1[param1[],param2]", None)),
            [(filter(Some("standard"), None, None, Some("test_1"), None), ('+', r"param1[],param2".to_string()))],
            "[] is balanced and should not split the parameters",
        );
        assert_eq!(
            parameters(TagsSelector::new(r".test_1[param1,param2[]]", None)),
            [(filter(Some("standard"), None, None, Some("test_1"), None), ('+', r"param1,param2[]".to_string()))],
            "[] is balanced and should not split the parameters",
        );
        assert_eq!(
            parameters(TagsSelector::new(r".test_1[param1\],param2]", None)),
            [(filter(Some("standard"), None, None, Some("test_1"), None), ('+', r"param1],param2".to_string()))],
            "] can be escaped",
        );
        assert_eq!(
            parameters(TagsSelector::new(r".test_1[param1\[\],param2]", None)),
            [(filter(Some("standard"), None, None, Some("test_1"), None), ('+', r"param1[],param2".to_string()))],
            "[ and ] can be escaped",
        );
        assert_eq!(
            parameters(TagsSelector::new(r".test_1[param1,param2\]]", None)),
            [(filter(Some("standard"), None, None, Some("test_1"), None), ('+', r"param1,param2]".to_string()))],
            "] can be escaped in second param",
        );
        assert_eq!(
            parameters(TagsSelector::new(r".test_1[par\am1,param2]", None)),
            [(filter(Some("standard"), None, None, Some("test_1"), None), ('+', r"par\am1,param2".to_string()))],
            "string containing backslashes should work",
        );
        assert_eq!(
            parameters(TagsSelector::new(r".test_1[par\\am1,param2]", None)),
            [(filter(Some("standard"), None, None, Some("test_1"), None), ('+', r"par\am1,param2".to_string()))],
            "string containing backslashes can be escaped",
        );
        assert_eq!(
            parameters(TagsSelector::new(r".test_1[should paste text and understand \\n newlines]", None)),
            [(
                filter(Some("standard"), None, None, Some("test_1"), None),
                ('+', r"should paste text and understand \n newlines".to_string()),
            )],
            "backslashes can be escaped",
        );
        assert_eq!(
            parameters(TagsSelector::new(r".test_method[test, with brackets\], and backslash\\ ]", None)),
            [(
                filter(Some("standard"), None, None, Some("test_method"), None),
                ('+', r"test, with brackets], and backslash\ ".to_string()),
            )],
            "backslashes can be escaped",
        );
    }

    /// `TestSelectorSelection.test_selector_selection`: the truth table of
    /// `check` (the plain `assertTrue(no_tags_obj)` lines of the source are
    /// typos for `tags.check(no_tags_obj)`).
    #[test]
    fn test_selector_selection() {
        let no_tags = || entry("Test_A", "test_x", "test_tests", "odoo.addons.test_tests.tests.test_tests_tags", &["standard", "post_install"]);
        let stock_tag = || entry("Test_B", "test_x", "test_tests", "odoo.addons.test_tests.tests.test_tests_tags", &["stock", "standard", "post_install"]);
        let multiple_tags = || entry("Test_C", "test_x", "test_tests", "odoo.addons.test_tests.tests.test_tests_tags", &["stock", "slow", "standard", "post_install"]);
        let multiple_tags_standard = || entry("Test_D", "test_x", "test_tests", "odoo.addons.test_tests.tests.test_tests_tags", &["standard", "slow", "post_install"]);
        let post_install = || entry("Test_E", "test_x", "test_tests", "odoo.addons.test_tests.tests.test_tests_tags", &["standard", "post_install"]);

        // if 'standard' in not explicitly removed, tests without tags are
        // considered tagged standard and they are run by default if
        // not explicitly deselected with '-standard' or if 'standard' is not
        // selected along with another test tag
        // same as "--test-tags=''" parameters:
        let tags = TagsSelector::new("", None);
        assert!(!tags.check(&mut no_tags()));

        // same as "--test-tags '+slow'":
        let tags = TagsSelector::new("+slow", None);
        assert!(!tags.check(&mut no_tags()));

        // same as "--test-tags '+slow,+fake'":
        let tags = TagsSelector::new("+slow,fake", None);
        assert!(!tags.check(&mut no_tags()));

        // same as "--test-tags '+slow,+standard'":
        let tags = TagsSelector::new("slow,standard", None);
        assert!(tags.check(&mut no_tags()));

        // same as "--test-tags '+slow,-standard'":
        let tags = TagsSelector::new("slow,-standard", None);
        assert!(!tags.check(&mut no_tags()));

        // same as "--test-tags '-slow,-standard'":
        let tags = TagsSelector::new("-slow,-standard", None);
        assert!(!tags.check(&mut no_tags()));

        // same as "--test-tags '-slow,+standard'":
        let tags = TagsSelector::new("-slow,+standard", None);
        assert!(tags.check(&mut no_tags()));

        let tags = TagsSelector::new("", None);
        assert!(!tags.check(&mut stock_tag()));

        let tags = TagsSelector::new("slow", None);
        assert!(!tags.check(&mut stock_tag()));

        let tags = TagsSelector::new("standard", None);
        assert!(tags.check(&mut stock_tag()));

        let tags = TagsSelector::new("slow,standard", None);
        assert!(tags.check(&mut stock_tag()));

        let tags = TagsSelector::new("slow,-standard", None);
        assert!(!tags.check(&mut stock_tag()));

        let tags = TagsSelector::new("+stock", None);
        assert!(tags.check(&mut stock_tag()));

        let tags = TagsSelector::new("stock,fake", None);
        assert!(tags.check(&mut stock_tag()));

        let tags = TagsSelector::new("stock,standard", None);
        assert!(tags.check(&mut stock_tag()));

        let tags = TagsSelector::new("-stock", None);
        assert!(!tags.check(&mut stock_tag()));

        let tags = TagsSelector::new("", None);
        assert!(!tags.check(&mut multiple_tags()));

        let tags = TagsSelector::new("-stock", None);
        assert!(!tags.check(&mut multiple_tags()));

        let tags = TagsSelector::new("-slow", None);
        assert!(!tags.check(&mut multiple_tags()));

        let tags = TagsSelector::new("slow", None);
        assert!(tags.check(&mut multiple_tags()));

        let tags = TagsSelector::new("slow,stock", None);
        assert!(tags.check(&mut multiple_tags()));

        let tags = TagsSelector::new("-slow,stock", None);
        assert!(!tags.check(&mut multiple_tags()));

        let tags = TagsSelector::new("slow,stock,-slow", None);
        assert!(!tags.check(&mut multiple_tags()));

        let tags = TagsSelector::new("", None);
        assert!(!tags.check(&mut multiple_tags_standard()));

        let tags = TagsSelector::new("standard", None);
        assert!(tags.check(&mut multiple_tags_standard()));

        let tags = TagsSelector::new("slow", None);
        assert!(tags.check(&mut multiple_tags_standard()));

        let tags = TagsSelector::new("slow,fake", None);
        assert!(tags.check(&mut multiple_tags_standard()));

        let tags = TagsSelector::new("-slow", None);
        assert!(!tags.check(&mut multiple_tags_standard()));

        let tags = TagsSelector::new("-standard", None);
        assert!(!tags.check(&mut multiple_tags_standard()));

        let tags = TagsSelector::new("-slow,-standard", None);
        assert!(!tags.check(&mut multiple_tags_standard()));

        let tags = TagsSelector::new("standard,-slow", None);
        assert!(!tags.check(&mut multiple_tags_standard()));

        let tags = TagsSelector::new("slow,-standard", None);
        assert!(!tags.check(&mut multiple_tags_standard()));

        // Mimic the real post_install use case
        // That uses a second tags selector
        let tags = TagsSelector::new("standard", None);
        let position = TagsSelector::new("post_install", None);
        assert!(tags.check(&mut post_install()) && position.check(&mut post_install()));

        // module part
        let tags = TagsSelector::new("/test_tests", None);
        assert!(tags.check(&mut no_tags()), "Test should match is module path");
        let tags = TagsSelector::new("/test_tests/tests/test_tests_tags.py", None);
        assert!(tags.check(&mut no_tags()), "Test should match is module path with file");

        let tags = TagsSelector::new("/account/tests/test_tests_tags.py", None);
        assert!(!tags.check(&mut no_tags()), "Test should not match another module path with file");

        // absolute path case (used by test-file): the absolute file path of
        // this very test file ends with the test's module path
        let tags = TagsSelector::new(
            "/some/addons/test_tests/tests/test_tests_tags.py",
            None,
        );
        assert!(tags.check(&mut no_tags()), "Test should match its absolute file path");
    }

    /// `TestSelectorSelection.test_selector_cross_module_selection`
    #[test]
    fn test_selector_cross_module_selection() {
        let instance = || {
            let mut instance = entry(
                "TestLintingCrossModule",
                "test_linting",
                "test_tests",
                "odoo.addons.test_tests.tests.test_tests_tags",
                &["standard", "post_install"],
            );
            instance.cross_module = true;
            instance
        };
        let available = ["base".to_string(), "mail".to_string(), "web".to_string()];

        let tags = TagsSelector::new("/base:TestLintingCrossModule", Some(&available));
        let mut test = instance();
        assert!(tags.check(&mut test), "The cross module test should be selected by its class and module");
        assert_eq!(test.test_modules, ["base"]);

        let tags = TagsSelector::new(":TestLintingCrossModule", Some(&available));
        let mut test = instance();
        assert!(tags.check(&mut test), "The cross module test should be selected by its class");
        assert_eq!(test.test_modules, ["base", "mail", "web"]);

        let tags = TagsSelector::new("/mail:TestLintingCrossModule", Some(&available));
        let mut test = instance();
        assert!(tags.check(&mut test), "The cross module test should be selected by its class and another module");
        assert_eq!(test.test_modules, ["mail"]);

        let tags = TagsSelector::new("/mail", Some(&available));
        let mut test = instance();
        assert!(tags.check(&mut test), "The cross module test should be selected any module");
        assert_eq!(test.test_modules, ["mail"]);

        let tags = TagsSelector::new("/mail,-:TestLintingCrossModule", Some(&available));
        let mut test = instance();
        assert!(
            !tags.check(&mut test),
            "The cross module test should not be selected if explicilty blacklisted by its class"
        );

        // Ensure that module is define in base for following checks
        // (`instance.__module__.split('.')[2] == 'test_tests'`)
        let tags = TagsSelector::new(":TestLintingCrossModule,-/base", Some(&available));
        let mut test = instance();
        assert!(
            tags.check(&mut test),
            "The cross module test should be selected by its class even when declaring module is blacklisted"
        );
        assert_eq!(test.test_modules, ["mail", "web"]);

        let tags = TagsSelector::new(":TestLintingCrossModule,-/base,-/web,-/mail ", Some(&available));
        let mut test = instance();
        assert!(
            !tags.check(&mut test),
            "The cross module test should not be selected by its class if the module list is empty"
        );

        let tags = TagsSelector::new(":TestLintingCrossModule,-/base,-/web.test_linting,-/mail.test_other ", Some(&available));
        let mut test = instance();
        assert!(tags.check(&mut test), "The cross module test should be selected for mail");
        assert_eq!(test.test_modules, ["mail"]);
    }

    /// `TestSelectorSelection.test_selector_parser_parameters`
    #[test]
    fn test_selector_parser_parameters() {
        let spec = ":FakeClassA[@web/test],-/web:FakeClassA[@web/test/x]";
        let tags = TagsSelector::new(spec, Some(&["base".to_string(), "mail".to_string(), "web".to_string()]));

        let mut fc = entry("FakeClassA", "test_x", "test_tests", "odoo.addons.test_tests.tests.test_tests_tags", &["standard", "post_install"]);
        fc.cross_module = true;
        tags.check(&mut fc);
        assert_eq!(fc.test_params, [('+', "@web/test".to_string()), ('-', "@web/test/x".to_string())]);
    }

    /// `TestSelectorSelection.test_selector_parser_cross_module_parameters`
    #[test]
    fn test_selector_parser_cross_module_parameters() {
        let spec = [
            "/test_tests:FakeClassA[failfast=0,filter=-livechat]",
            "/other[notForThisClass]",
            "-/test_tests:FakeClassA[arg1,arg2]",
        ]
        .join(",");
        let tags = TagsSelector::new(&spec, None);

        let mut fc = entry("FakeClassA", "test_x", "test_tests", "odoo.addons.test_tests.tests.test_tests_tags", &["standard", "post_install"]);
        tags.check(&mut fc);
        assert_eq!(
            fc.test_params,
            [
                ('+', "failfast=0,filter=-livechat".to_string()),
                ('-', "arg1,arg2".to_string()),
            ]
        );
    }

    /// `TestSelectorSelection.test_negative_parameters_translate`
    #[test]
    fn test_negative_parameters_translate() {
        let myself = || {
            entry(
                "TestSelectorSelection",
                "test_negative_parameters_translate",
                "test_tests",
                "odoo.addons.test_tests.tests.test_tests_tags",
                &["standard", "post_install"],
            )
        };

        let tags = TagsSelector::new(".test_negative_parameters_translate", None);
        assert!(tags.check(&mut myself()), "Sanity check");
        let mut test = myself();
        tags.check(&mut test);
        assert_eq!(test.test_params, []);

        let tags = TagsSelector::new("/other_module,-.test_negative_parameters_translate[someparam]", None);
        assert!(
            !tags.check(&mut myself()),
            "we don't expect a negative parameter to enable the test if not enabled in other tags"
        );
        let mut test = myself();
        tags.check(&mut test);
        assert_eq!(test.test_params, []);

        let tags = TagsSelector::new("/test_tests,-.test_negative_parameters_translate[someparam]", None);
        assert!(tags.check(&mut myself()), "A negative parametric tag should not disable the test");
        let mut test = myself();
        tags.check(&mut test);
        assert_eq!(test.test_params, [('-', "someparam".to_string())]);

        let tags = TagsSelector::new("-.test_negative_parameters_translate[someparam]", None);
        assert!(
            tags.check(&mut myself()),
            "we don't expect a single negative parameter to disable the test that should run by edfault"
        );
        let mut test = myself();
        tags.check(&mut test);
        assert_eq!(test.test_params, [('-', "someparam".to_string())]);

        let tags = TagsSelector::new("/test_tests,-.test_negative_parameters_translate", None);
        assert!(
            !tags.check(&mut myself()),
            "Sanity check, a negative parametric tag without params still disable the test"
        );
        let mut test = myself();
        tags.check(&mut test);
        assert_eq!(test.test_params, []);

        let tags = TagsSelector::new(".test_negative_parameters_translate[-someparam]", None);
        assert!(tags.check(&mut myself()), "A parametric tag should enable test");
        let mut test = myself();
        tags.check(&mut test);
        assert_eq!(test.test_params, [('+', "-someparam".to_string())]);
    }
}
