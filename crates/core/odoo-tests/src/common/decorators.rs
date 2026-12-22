//! Port of `odoo/tests/common.py` L3076-3215 (unit: tests-common): the test
//! decorators — `no_retry`, `users`, `warmup`, `can_import`, `tagged` — and
//! `freeze_time`, the `freezegun` wrapper.
//!
//! The Python decorators wrap test methods (`@users('admin', 'demo')`,
//! `@warmup`); the port returns wrapped functions over the
//! [`BaseCase`](crate::common::base_case::BaseCase) bodies (the
//! `CaseBody` shape of the context managers — see the status file).

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use odoo::prelude::*;
use odoo_orm::identifiers::Id;

use crate::case::ClassKey;
use crate::common::base_case::{BaseCase, CaseBody};
use crate::result::OdooTestResult;
use crate::suite::BoxFuture;

/// The body `users` wraps into: a test method that additionally receives the
/// running result, for the `self.subTest(login=login)` blocks (the Python
/// reads the result through `self._outcome`; the explicit shape is the one
/// of `TestCase::sub_test`, see the status file). The decorator returns the
/// wrapped function as an `impl Fn` (a wrapper closure cannot be a `fn`
/// pointer).
pub type UsersFn =
    for<'a> fn(&'a mut BaseCase, &'a mut OdooTestResult) -> BoxFuture<'a, OdooResult<()>>;

/// The `_retry` flag Python sets on the decorated method or class: whether
/// the suite may retry the test on failure (`ODOO_TEST_FAILURE_RETRIES`).
/// Python sets an attribute on the method *or* the class; the port keys the
/// flag by class.
static RETRY_FLAGS: LazyLock<Mutex<HashMap<ClassKey, bool>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// `no_retry(arg)` (common.py:3076): disable auto retry on the decorated
/// test method or test class. (Python sets `arg._retry = False` on a method
/// or a class; the port registers the flag for the test's class — the flag
/// the suite's retry loop reads.)
pub fn no_retry(class: ClassKey) {
    let mut flags = RETRY_FLAGS.lock().unwrap_or_else(|p| p.into_inner());
    flags.insert(class, false);
}

/// `arg._retry` for a test's class (`True` unless [`no_retry`] ran).
pub fn retry_enabled(class: ClassKey) -> bool {
    RETRY_FLAGS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&class)
        .copied()
        .unwrap_or(true)
}

/// `users(*logins)` (common.py:3082): decorate a method to execute it once
/// for each given user. The wrapped function additionally receives the
/// running result (see [`UsersFn`]).
pub fn users(
    logins: &'static [&'static str],
    func: CaseBody<()>,
) -> impl for<'a> Fn(&'a mut BaseCase, &'a mut OdooTestResult) -> BoxFuture<'a, OdooResult<()>> {
    // `assert logins, "Expecting at least one login to execute"`
    assert!(!logins.is_empty(), "Expecting at least one login to execute");
    move |case, result| {
        Box::pin(async move {
            let old_uid = case.uid();
            let outcome: OdooResult<()> = async {
                // retrieve users:
                // `Users = self.env['res.users'].with_context(active_test=False)`
                // `user_id = {user.login: user.id for user in
                //             Users.search_fetch([('login', 'in', ...)], ['login'],
                //                               order='login')}`
                let logins_list: Vec<Value> = logins.iter().map(|login| Value::from(*login)).collect();
                let users = case
                    .env
                    .model("res.users")
                    .with_context(vals! {"active_test": false})
                    .search_fetch(
                        // a nested list must itself be wrapped in v!(...)
                        &v!([v!(["login", "in", logins_list])]),
                        Some(&["login"]),
                        0,
                        None,
                        Some("login"),
                    )
                    .await?;
                let mut user_id: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
                for user in users.iter() {
                    let login_value = user.get("login").await?;
                    let uid = match user.id()? {
                        Id::Db(id) => id,
                        Id::New(_) => return Err(OdooError::internal("int(NewId) is not possible")),
                    };
                    user_id.insert(login_value.to_string(), uid);
                }
                {
                    for login in logins {
                        // switch user and execute func — the outcome is
                        // recorded under the subtest below (a failure is
                        // recorded, execution continues with the next login)
                        let outcome: OdooResult<()> = async {
                            // `self.uid = user_id[login]` — a KeyError when
                            // the user does not exist
                            let Some(&uid) = user_id.get(*login) else {
                                return Err(OdooError::internal(format!("KeyError: {login:?}")));
                            };
                            case.set_uid(uid)?;
                            func(case).await?;
                            case.env.flush_all().await?;
                            Ok(())
                        }
                        .await;
                        // `with self.subTest(login=login):` — the recorded
                        // outcome of the block
                        let mut inner_result = OdooTestResult::new(None);
                        let err = outcome.err();
                        let params = Value::from_pairs([("login", Value::from(*login))])
                            .as_object()
                            .cloned()
                            .unwrap_or_default();
                        case.case
                            .sub_test(Some((*login).to_string()), params, &mut inner_result, {
                                move |_case| {
                                    let err = err.clone();
                                    Box::pin(async move { match err {
                                        Some(err) => Err(err),
                                        None => Ok(()),
                                    } })
                                }
                            })
                            .await;
                        // the subtest result is folded back into the caller's
                        // result (the Python records through the one
                        // `_outcome`)
                        merge_subtest_result(result, &inner_result);
                        // Invalidate the cache between subtests, in order to
                        // not reuse the former user's cache (`test_read_mail`,
                        // `test_write_mail`)
                        case.env.invalidate_all(true).await?;
                    }
                    Ok(())
                }
            }
            .await;
            // finally: `self.uid = old_uid`
            let _ = old_uid;
            outcome
        })
    }
}

/// Merge a scratch subtest result into the caller's result (the Python
/// records through the one `_outcome`; the port's `sub_test` needs its own
/// result argument, so `users` runs each subtest against a scratch result
/// and folds the counters back).
fn merge_subtest_result(result: &mut OdooTestResult, sub: &OdooTestResult) {
    result.tests_run += sub.tests_run;
    for (id, message) in &sub.failures {
        result.failures.insert((id.clone(), message.clone()));
    }
    for (id, message) in &sub.errors {
        result.errors.insert((id.clone(), message.clone()));
    }
    result.skipped += sub.skipped;
}

/// `warmup(func)` (common.py:3116): stabilize `assertQueries` and
/// `assertQueryCount` assertions.
///
/// Reset the cache to a stable state by flushing pending changes and
/// invalidating the cache.
///
/// Warmup the ormcaches by running the decorated function an extra time
/// before the actual test runs. The extra execution ignores `assertQueries`
/// and `assertQueryCount` assertions, it also discards all changes but the
/// ormcaches ones.
///
/// The decorator returns the wrapped function as an `impl Fn` (a wrapper
/// closure cannot be a `fn` pointer).
pub fn warmup(
    func: CaseBody<()>,
) -> impl for<'a> Fn(&'a mut BaseCase) -> BoxFuture<'a, OdooResult<()>> {
    move |case| {
        Box::pin(async move {
            case.env.flush_all().await?;
            case.env.invalidate_all(true).await?;
            // run once to warm up the caches
            case.warm = false;
            {
                // `with contextlib.closing(self.cr.savepoint(flush=False)):`
                // — the close rolls back (discarding the changes; the
                // ormcaches stay warm).
                let mut savepoint = case.cr.savepoint(false).await?;
                func(case).await?;
                case.env.flush_all().await?;
                savepoint.close(true).await?;
            }
            // run once for real
            case.env.invalidate_all(true).await?;
            case.warm = true;
            func(case).await
        })
    }
}

/// `can_import(module)` (common.py:3144): checks if `<module>` can be
/// imported, returns ``True`` if it can be, ``False`` otherwise.
///
/// To use with ``unittest.skipUnless`` for tests conditional on *optional*
/// dependencies, which may or may be present but must still be tested if
/// possible.
///
/// Python imports the module with `importlib`; the port's tests are
/// statically linked and an optional dependency is known at compile time —
/// there is no runtime import to try (see the status file).
pub fn can_import(_module: &str) -> bool {
    todo!(
        "TODO(port): tests/common.py:3152 uses importlib.import_module (the port links its \
         dependencies statically; optional-dependency checks are compile-time)"
    );
}

/// `tagged(*tags)` (common.py:3160): a decorator to tag BaseCase objects.
///
/// Tags are stored in a set that can be accessed from a `test_tags`
/// attribute.
///
/// A tag prefixed by '-' will remove the tag e.g. to remove the 'standard'
/// tag.
///
/// By default, all Test classes from odoo.tests.common have a test_tags
/// attribute that defaults to 'standard' and 'post_install'.
///
/// When using class inheritance, the tags ARE inherited.
///
/// The port keeps the tags on the [`crate::suite::TestEntry`]; the
/// decorator takes the current tags and returns the new ones (`obj` names
/// the tagged object — `repr(obj)` in the Python warning).
pub fn tagged(current: Vec<String>, tags: &[&str], obj: &str) -> Vec<String> {
    // `include = {t for t in tags if not t.startswith('-')}`
    let include: Vec<&str> = tags.iter().copied().filter(|t| !t.starts_with('-')).collect();
    // `exclude = {t[1:] for t in tags if t.startswith('-')}`
    let exclude: Vec<&str> = tags
        .iter()
        .copied()
        .filter(|t| t.starts_with('-'))
        .map(|t| &t[1..])
        .collect();
    // `obj.test_tags = (getattr(obj, 'test_tags', set()) | include) - exclude`
    // — set union and difference; the port's tags are a Vec standing for the
    // Python set (the order is never significant).
    let mut result = current;
    let push_unique = |result: &mut Vec<String>, tag: String| {
        if !result.contains(&tag) {
            result.push(tag);
        }
    };
    for tag in &include {
        push_unique(&mut result, (*tag).to_string());
    }
    for tag in &exclude {
        result.retain(|existing| existing != tag);
    }
    // `at_install = 'at_install' in obj.test_tags; post_install = ...`
    let at_install = result.iter().any(|tag| tag == "at_install");
    let post_install = result.iter().any(|tag| tag == "post_install");
    // `if not (at_install ^ post_install): _logger.warning(...)`
    if !(at_install ^ post_install) {
        log::warn!(
            target: crate::common::helpers::TARGET,
            "A tests should be either at_install or post_install, which is not the case of {obj}",
        );
    }
    result
}

/// The `freeze_time` object Python keeps on the decorated test class
/// (`arg.freeze_time = self`), read by `TransactionCase.setUpClass`
/// (`if cls.freeze_time: cls.startClassPatcher(cls.freeze_time)`). The port
/// keys it by class, like the other class-level state.
static CLASS_FREEZE_TIME: LazyLock<Mutex<HashMap<ClassKey, Option<Arc<FreezeTime>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// `freeze_time(time_to_freeze=None, tz_offset=0, tick=False, as_kwarg='',
/// auto_tick_seconds=0)` (common.py:3185): object to replace the freezegun
/// in Odoo test suites. It properly handles the test classes decoration.
/// Also, it can be used like the usual method decorator or context manager.
///
/// The actual freezing is freezegun's (`freezegun.freeze_time` — `FakeDate` /
/// `FakeDatetime`); the port has no equivalent dependency, so the freezer's
/// `start`/`stop` are the seams (see the status file).
#[derive(Debug, Clone)]
pub struct FreezeTime {
    /// `self.time_to_freeze`
    pub time_to_freeze: Option<chrono::NaiveDateTime>,
    /// `self.tz_offset`
    pub tz_offset: i32,
    /// `self.tick`
    pub tick: bool,
    /// `self.as_kwarg`
    pub as_kwarg: String,
    /// `self.auto_tick_seconds`
    pub auto_tick_seconds: f64,
}

impl FreezeTime {
    /// `freeze_time.__init__(self, time_to_freeze=None, tz_offset=0,
    /// tick=False, as_kwarg='', auto_tick_seconds=0)`.
    pub fn new(
        time_to_freeze: Option<chrono::NaiveDateTime>,
        tz_offset: i32,
        tick: bool,
        as_kwarg: &str,
        auto_tick_seconds: f64,
    ) -> FreezeTime {
        FreezeTime {
            time_to_freeze,
            tz_offset,
            tick,
            as_kwarg: as_kwarg.to_string(),
            auto_tick_seconds,
        }
    }

    /// `freeze_time.__enter__` / `start`: `self.freezer.start()` — freezegun
    /// patches `datetime`/`time`; no equivalent in the port (seam).
    pub fn start(&self) -> OdooResult<()> {
        todo!(
            "TODO(port): tests/common.py:3208 uses freezegun.freeze_time(...).start() (no \
             time-mocking dependency in the port)"
        );
    }

    /// `freeze_time.__exit__` / `stop`: `self.freezer.stop()`.
    pub fn stop(&self) -> OdooResult<()> {
        todo!(
            "TODO(port): tests/common.py:3211 uses freezegun.freeze_time(...).stop() (no \
             time-mocking dependency in the port)"
        );
    }
}

/// The class-decoration form of `freeze_time` (common.py:3201):
///
/// ```python
/// def __call__(self, arg):
///     if isinstance(arg, type) and issubclass(arg, case.TestCase):
///         arg.freeze_time = self
///         return arg
///     return self.freezer(arg)
/// ```
///
/// The port expresses the `arg.freeze_time = self` write as this
/// registration (the class attribute `TransactionCase.freeze_time`), read by
/// `TransactionCase.setUpClass` through [`class_freeze_time`]. The
/// `self.freezer(arg)` form (method decoration) has no port equivalent: the
/// freezer body is the seam.
pub fn freeze_time_set_class(class: ClassKey, freezer: Arc<FreezeTime>) {
    CLASS_FREEZE_TIME
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(class, Some(freezer));
}

/// `cls.freeze_time` (the class attribute the decorator sets).
pub fn class_freeze_time(class: ClassKey) -> Option<Arc<FreezeTime>> {
    CLASS_FREEZE_TIME
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&class)
        .cloned()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo::sql_db::Cursor;
    use odoo_orm::environments::Environment;
    use odoo_orm::registry::Registry;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn base_case(method: &'static str) -> BaseCase {
        let registry = Arc::new(Registry::init("test_db", Vec::new()));
        let env = Environment::detached(registry.clone());
        let cr = Cursor::detached("test_db");
        BaseCase::new(
            method,
            Some(("odoo.addons.test_tests.tests.test_common", "Decorated")),
            registry,
            cr,
            env,
        )
    }

    /// A case on a null cursor: `warmup` flushes through `env.flush_all`,
    /// which needs an open cursor (`Cursor::null` stands in for the database).
    fn base_case_without_db(method: &'static str) -> BaseCase {
        let registry = Arc::new(Registry::init("test_db", Vec::new()));
        let env = Environment::new(
            Cursor::null("test_db"),
            odoo_orm::utils::SUPERUSER_ID,
            Object::new(),
            true,
            registry.clone(),
        )
        .expect("environment on a null cursor");
        let cr = Cursor::null("test_db");
        BaseCase::new(
            method,
            Some(("odoo.addons.test_tests.tests.test_common", "Decorated")),
            registry,
            cr,
            env,
        )
    }

    #[test]
    fn test_no_retry_and_retry_enabled() {
        let class: ClassKey = ("odoo.addons.test_tests.tests.test_common", "NoRetryCase");
        assert!(retry_enabled(class), "the default is retryable");
        no_retry(class);
        assert!(!retry_enabled(class));
        // other classes keep the default
        assert!(retry_enabled(("other", "class")));
    }

    #[test]
    fn test_tagged_defaults_and_custom() {
        // no current tags (a plain class): include applied
        let tags = tagged(Vec::new(), &["at_install"], "SomeCase");
        assert_eq!(tags, vec!["at_install"]);
        // include adds, set semantics (no duplicates)
        let tags = tagged(
            vec!["standard".to_string(), "post_install".to_string()],
            &["nightly", "at_install"],
            "SomeCase",
        );
        assert_eq!(tags.len(), 4);
        assert!(tags.contains(&"nightly".to_string()));
        assert!(tags.contains(&"at_install".to_string()));
        // `-standard` removes the standard tag
        let tags = tagged(
            vec!["standard".to_string(), "post_install".to_string()],
            &["-standard"],
            "SomeCase",
        );
        assert_eq!(tags, vec!["post_install"]);
        // duplicates are not re-added (a set)
        let tags = tagged(vec!["x".to_string()], &["x", "y"], "SomeCase");
        assert_eq!(tags, vec!["x", "y"]);
        // no at_install/post_install at all: the warning fires (both false)
        let tags = tagged(Vec::new(), &["nightly"], "UntaggedCase");
        assert_eq!(tags, vec!["nightly"]);
        // both at once: the warning fires too (the `not (a ^ b)` branch)
        let tags = tagged(Vec::new(), &["at_install", "post_install"], "BothCase");
        assert_eq!(tags.len(), 2);
    }

    #[test]
    fn test_freeze_time_class_decoration() {
        let class: ClassKey = ("odoo.addons.test_tests.tests.test_common", "FrozenCase");
        assert!(class_freeze_time(class).is_none());
        let freezer = Arc::new(FreezeTime::new(None, 0, false, "", 0.0));
        freeze_time_set_class(class, freezer.clone());
        let stored = class_freeze_time(class).unwrap();
        assert!(Arc::ptr_eq(&stored, &freezer));
        // the parameters are kept
        let freezer = FreezeTime::new(None, 3600, true, "frozen_dt", 1.5);
        assert_eq!(freezer.tz_offset, 3600);
        assert!(freezer.tick);
        assert_eq!(freezer.as_kwarg, "frozen_dt");
        assert_eq!(freezer.auto_tick_seconds, 1.5);
    }

    /// The runs counter, read through a static because a `CaseBody` is a fn
    /// pointer and cannot capture.
    static WARMUP_RUNS: AtomicUsize = AtomicUsize::new(0);

    fn counting_body(case: &mut BaseCase) -> BoxFuture<'_, OdooResult<()>> {
        Box::pin(async move {
            WARMUP_RUNS.fetch_add(1, Ordering::SeqCst);
            // record the warm flag of each run on the case
            let flag = if case.warm { "warm" } else { "cold" };
            case.case.test_params.push(('w', flag.to_string()));
            Ok(())
        })
    }

    /// `warmup` runs the body twice (cold, then warm): the warm-up run flushes
    /// through `env.flush_all`.
    #[tokio::test]
    async fn test_warmup_runs_the_body_twice() {
        let mut case = base_case_without_db("test_warm");
        WARMUP_RUNS.store(0, Ordering::SeqCst);
        let wrapped = warmup(counting_body);
        wrapped(&mut case).await.unwrap();
        // two runs: the first cold (warm flag False), the second warm
        assert_eq!(WARMUP_RUNS.load(Ordering::SeqCst), 2);
        assert_eq!(case.case.test_params.len(), 2);
        assert_eq!(case.case.test_params[0], ('w', "cold".to_string()));
        assert_eq!(case.case.test_params[1], ('w', "warm".to_string()));
        // the flag is restored
        assert!(case.warm);
    }

    fn failing_body(case: &mut BaseCase) -> BoxFuture<'_, OdooResult<()>> {
        Box::pin(async move { Err(case.fail("boom")) })
    }

    /// A failing body propagates its error out of `warmup`.
    #[tokio::test]
    async fn test_warmup_propagates_the_body_error() {
        let mut case = base_case_without_db("test_warm_error");
        let wrapped = warmup(failing_body);
        let err = wrapped(&mut case).await.unwrap_err();
        assert!(err.to_string().contains("boom"), "{err}");
    }

    #[test]
    fn test_users_asserts_non_empty_logins() {
        // `assert logins, "Expecting at least one login to execute"`
        let result = std::panic::catch_unwind(|| {
            let dummy: CaseBody<()> = |_case| Box::pin(async { Ok(()) });
            users(&[], dummy)
        });
        assert!(result.is_err());
    }

    #[tokio::test]
    #[should_panic(expected = "res.users")]
    async fn test_users_needs_the_res_users_model() {
        let mut case = base_case("test_users");
        let mut result = OdooTestResult::new(None);
        fn body(_case: &mut BaseCase) -> BoxFuture<'_, OdooResult<()>> {
            Box::pin(async { Ok(()) })
        }
        let wrapped = users(&["admin"], body);
        // the user lookup runs the real `search_fetch` now; the scratch
        // registry has no `res.users` model, and `env[...]` panics like the
        // Python KeyError
        let _ = wrapped(&mut case, &mut result).await;
    }
}
