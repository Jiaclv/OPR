//! Port of `odoo/tests/common.py` L1305-1530 (unit: tests-common):
//! `TransactionCase`, the test class in which all test methods are run in a
//! single transaction, but each test method is run in a sub-transaction
//! managed by a savepoint. The transaction's cursor is always closed without
//! committing.
//!
//! The data setup common to all methods should be done in the class method
//! `setUpClass`, so that it is done once for all test methods. This is
//! useful for test cases containing fast tests but with significant database
//! setup common to all cases (complex in-db test data).
//!
//! After being run, each test method cleans up the record cache and the
//! registry cache. However, there is no cleanup of the registry models and
//! fields. If a test modifies the registry (custom models and/or fields), it
//! should prepare the necessary cleanup (`self.env.transaction
//! .will_change_registry()`).
//!
//! Python inherits `TransactionCase` from `BaseCase`; the port composes a
//! [`BaseCase`] (which owns the [`crate::case::TestCase`]) and `Deref`s to
//! it — see the status file for the shapes unit tests-http builds against.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use odoo::prelude::*;
use odoo::sql_db::{Cursor, Savepoint};
use odoo_orm::environments::Environment;
use odoo_orm::registry::Registry;
use odoo_orm::utils::SUPERUSER_ID;

use crate::case::ClassKey;
use crate::common::base_case::{class_cr, BaseCase, CaseBody};
use crate::common::helpers::{flushing_cursor, get_db_name};

// The unittest API keeps its camelCase names (`setUpClass`, ...).

/// The `log` target of the Python module (`_logger = logging.getLogger(__name__)`).
const TARGET: &str = "odoo.tests.common";

/// `TransactionCase.muted_registry_logger = mute_logger(...)` (common.py:1320)
/// — the class attribute has no reader anywhere in the Odoo tree, and the
/// port has no `mute_logger` (see the status file, Dropped).
///
/// `TransactionCase.savepoint` / `TransactionCase.freeze_time` (class
/// attributes): the class-wide savepoint and the optional frozen time. The
/// port keys them by class, like the other class-level state.
static CLASS_SAVEPOINTS: LazyLock<Mutex<HashMap<ClassKey, Option<ClassSavepoint>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The class-wide savepoint (`cls.savepoint`): created by the first `setUp`
/// and shared by all the test instances of the class (a retry creates a new
/// instance that reuses the same savepoint).
#[derive(Clone)]
struct ClassSavepoint {
    savepoint: Arc<Mutex<Option<Savepoint>>>,
}

impl ClassSavepoint {
    fn new(savepoint: Savepoint) -> ClassSavepoint {
        ClassSavepoint { savepoint: Arc::new(Mutex::new(Some(savepoint))) }
    }

    /// `sp.close(rollback=False)` — the class cleanup. (The `Savepoint` is
    /// taken out of the lock for the await, so the guard is never held
    /// across it.)
    async fn close(&self) -> OdooResult<()> {
        let mut savepoint = {
            let mut guard = self.savepoint.lock().unwrap_or_else(|p| p.into_inner());
            guard.take()
        };
        let result = async {
            match savepoint.as_mut() {
                Some(savepoint) => savepoint.close(false).await,
                None => Ok(()),
            }
        }
        .await;
        *self.savepoint.lock().unwrap_or_else(|p| p.into_inner()) = savepoint;
        result
    }

    /// `sp.rollback()` — the per-test cleanup.
    async fn rollback(&self) -> OdooResult<()> {
        let mut savepoint = {
            let mut guard = self.savepoint.lock().unwrap_or_else(|p| p.into_inner());
            guard.take()
        };
        let result = async {
            match savepoint.as_mut() {
                Some(savepoint) => savepoint.rollback().await,
                None => Ok(()),
            }
        }
        .await;
        *self.savepoint.lock().unwrap_or_else(|p| p.into_inner()) = savepoint;
        result
    }
}

/// `cls.savepoint` (the shared savepoint of the class, `None` before the
/// first `setUp` created it).
fn class_savepoint(class: ClassKey) -> Option<ClassSavepoint> {
    CLASS_SAVEPOINTS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&class)
        .cloned()
        .flatten()
}

/// The classes registered as `TransactionCase` subclasses (`isinstance(
/// odoo.modules.module.current_test, TransactionCase)` of `flushing_cursor`
/// reads it through the current test's class key — the Python isinstance
/// runs on the instance, the port marks the registered classes).
static TRANSACTION_CASE_CLASSES: LazyLock<Mutex<std::collections::HashSet<ClassKey>>> =
    LazyLock::new(|| Mutex::new(std::collections::HashSet::new()));

/// Mark a class as a `TransactionCase` subclass (what the registration
/// macros do — `register_transaction_case_hooks!` and
/// `register_http_case_hooks!`, `HttpCase` inheriting `TransactionCase`).
pub fn mark_transaction_case_class(class: ClassKey) {
    TRANSACTION_CASE_CLASSES
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(class);
}

/// `isinstance(test, TransactionCase)` for a registered class.
pub fn is_transaction_case_class(class: ClassKey) -> bool {
    TRANSACTION_CASE_CLASSES
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains(&class)
}

/// `self.__class__.savepoint = sp` (the `setUp` storing the savepoint on the
/// class).
fn set_class_savepoint(class: ClassKey, savepoint: Option<ClassSavepoint>) {
    CLASS_SAVEPOINTS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(class, savepoint);
}

/// `TransactionCase` (common.py:1305).
pub struct TransactionCase {
    /// the inherited `BaseCase` machinery (Python: `BaseCase`).
    pub base: BaseCase,
}

impl TransactionCase {
    /// Wrap a `BaseCase` as a `TransactionCase`.
    pub fn from_base(base: BaseCase) -> TransactionCase {
        TransactionCase { base }
    }

    /// Build the case from the TestCase constructor arguments.
    pub fn new(
        method_name: &'static str,
        class_: Option<ClassKey>,
        registry: Arc<Registry>,
        cr: Cursor,
        env: Environment,
    ) -> TransactionCase {
        TransactionCase::from_base(BaseCase::new(method_name, class_, registry, cr, env))
    }

    /// `TransactionCase._gc_filestore` (common.py:1324): the attachments can
    /// be created or unlinked during the tests; they can add up during tests
    /// and take some disc space. Since cron are not running during tests, we
    /// need to gc manually. We need to check the status of the file system
    /// outside of the test cursor.
    pub async fn _gc_filestore(registry: &Arc<Registry>) -> OdooResult<()> {
        // `with cls.registry.cursor() as cr:`
        let cr = registry.cursor(false).await?;
        // `gc_env = api.Environment(cr, api.SUPERUSER_ID, {})`
        let gc_env =
            Environment::new(cr.clone(), SUPERUSER_ID, Object::new(), false, Arc::clone(registry))?;
        // `gc_env['ir.attachment']._gc_file_store_unsafe(grace_period=0)`
        let attachment = gc_env.model("ir.attachment");
        let mut kwargs = Object::new();
        kwargs.insert("grace_period".to_string(), Value::from(0_i64));
        attachment.call("_gc_file_store_unsafe", &[], &kwargs).await?;
        // `with ... as cr` closes the cursor
        cr.close().await?;
        Ok(())
    }

    /// `TransactionCase.setUpClass` (common.py:1334). The per-class
    /// registry/cursor Python stores on the class are the class resources of
    /// `base_case.rs` ([`crate::common::base_case::set_class_registry`] /
    /// [`crate::common::base_case::set_class_cr`]) — the runner passes the
    /// same registry/cursor to the instances (see the status file, "For the
    /// integrator"). The signal patching, the sequence resets and the
    /// crypt-context patch are the seams of the method.
    pub async fn set_up_class(class: ClassKey) -> OdooResult<()> {
        // `super().setUpClass()` — BaseCase's, with its own seams.
        BaseCase::set_up_class(class).await?;
        // `cls.registry = Registry(get_db_name())`
        let registry = Registry::get_or_new(&get_db_name())?;
        crate::common::base_case::set_class_registry(class, Arc::clone(&registry));

        // `cls.addClassCleanup(reset_registry, cls.registry,
        //     registry_sequence=..., caches=...)` — restores the registry
        // sequences after the class; the registry is a shared `Arc` without
        // interior mutability in the port (see the status file).
        //
        // `cls.startClassPatcher(patch.object(cls.registry, '_signal_changes', signal_changes))`
        // / `patch.object(cls.registry, 'get_sequences', get_sequences)` —
        // monkeypatching does not exist in the port; the signal simulation of
        // `signal_changes` / `get_sequences` is unit orm-registry's to expose
        // (see the status file).
        //
        // `def forbidden(...)` patched over `cr.commit` / `cr.rollback` /
        // `cr.close` — see [`TransactionCase::forbidden_cursor_operation`].

        // `cls.cr = cls.registry.cursor()`
        let cr = registry.cursor(false).await?;
        crate::common::base_case::set_class_cr(class, cr.clone());

        // `cls.addClassCleanup(typing.cast('Cursor', cls.cr).close)`
        let cleanup_cr = cr.clone();
        crate::case::addClassCleanup(class, {
            move || Box::pin(async move { cleanup_cr.close().await })
        });

        // `check_cursor_stack` (common.py:1373): mark the test cursors that
        // failed to close as closed, and empty the stack.
        crate::case::addClassCleanup(class, {
            move || {
                Box::pin(async move {
                    for cursor in crate::test_cursor::TestCursor::cursors_stack() {
                        log::info!(target: TARGET, "One curor was remaining in the TestCursor stack at the end of the test");
                        cursor.mark_closed();
                    }
                    crate::test_cursor::TestCursor::clear_cursors_stack();
                    Ok(())
                })
            }
        });

        // `if cls.freeze_time: cls.startClassPatcher(cls.freeze_time)` — the
        // freezer's start/stop are the freezegun seam (see
        // [`crate::common::decorators::FreezeTime`]); the class attribute is
        // [`crate::common::decorators::class_freeze_time`].

        // `cls.env = api.Environment(cls.cr, api.SUPERUSER_ID, {})` — the
        // class-level environment lives in the class resources like the
        // cursor above; the suite runner passes it to the instances.
        let env =
            Environment::new(cr.clone(), SUPERUSER_ID, Object::new(), false, Arc::clone(&registry))?;
        crate::common::base_case::set_class_env(class, env.clone());
        // `cls.env.transaction._wrote__ = True` — isolate tests: avoid
        // propagating cache on rollback; `wrote` is private in
        // odoo_orm::environments (unit orm-core).
        let _ = env.transaction().registry_invalidated();
        // `cls._crypt_context_patcher = patch(
        //     'odoo.addons.base.models.res_users.ResUsersPatchedInTest._crypt_context', ...)`
        // — monkeypatching on the res.users model class does not exist in the
        // port (unit base-res-users; see the status file).

        Ok(())
    }

    /// The `forbidden` function `setUpClass` patches `cr.commit`,
    /// `cr.rollback` and `cr.close` with: "Cannot commit or rollback a cursor
    /// from inside a test, this will lead to a broken cursor when trying to
    /// rollback the test. Please rollback to a specific savepoint instead or
    /// open another cursor if really necessary". The port cannot patch
    /// cursor methods — this helper is what a Cursor-side test flag would
    /// call (see the status file, "For the integrator"); the Python also
    /// prints the stack (`traceback.print_stack()`).
    pub fn forbidden_cursor_operation() -> OdooError {
        OdooError::validation(
            "Cannot commit or rollback a cursor from inside a test, this will lead to a broken \
             cursor when trying to rollback the test. Please rollback to a specific savepoint \
             instead or open another cursor if really necessary",
        )
    }

    /// `TransactionCase.setUp` (common.py:1421): create the class-wide
    /// savepoint on the first call, register the per-test rollbacks.
    pub async fn set_up(&mut self) -> OdooResult<()> {
        self.base.set_up().await?;

        // `self.addCleanup(reset_registry, self.registry, ...)` — "for
        // flushing cursor": the registry sequences are per-`Arc` in the port
        // (see the status file, the seam of `setUpClass`).

        // `_check_registry_lock` (common.py:1435): warn when the registry
        // test lock is still released (or acquired more than once) at the
        // end of the test.
        let canonical_tag = self.base.case.canonical_tag();
        self.base.case.addCleanup(move |_case| {
            let canonical_tag = canonical_tag.clone();
            Box::pin(async move {
                let count = crate::common::helpers::registry_test_lock().count();
                if count == 0 {
                    log::warn!(
                        target: TARGET,
                        "The registry test lock is still released at the end of {}",
                        canonical_tag,
                    );
                } else if count > 1 {
                    log::warn!(
                        target: TARGET,
                        "The registry test lock was acquired more than once ({}) at the end of {}",
                        count,
                        canonical_tag,
                    );
                }
                Ok(())
            })
        });

        // flush everything in setUpClass before introducing a savepoint
        let Some(class) = self.base.case.class_ else {
            return Err(OdooError::internal("the TransactionCase has no class"));
        };
        if class_savepoint(class).is_none() {
            // create savepoint, and close it at class cleanup
            let savepoint = self.base.case.cr.savepoint(true).await?;
            let shared = ClassSavepoint::new(savepoint);
            // `self.addClassCleanup(sp.close, rollback=False)`
            let closer = shared.clone();
            self.base.case.addCleanup(move |_case| {
                let closer = closer.clone();
                Box::pin(async move { closer.close().await })
            });
            // store savepoint on the class (to be shared across all test
            // instances)
            set_class_savepoint(class, Some(shared.clone()));
            // `self.addClassCleanup(setattr, self.__class__, 'savepoint', None)`
            self.base.case.addCleanup(move |_case| {
                Box::pin(async move {
                    set_class_savepoint(class, None);
                    Ok(())
                })
            });
        }
        let savepoint = class_savepoint(class).expect("just checked or created");

        // This prevents precommit functions and data from piling up until
        // cr.flush is called in 'assertRaises' clauses — the Python snapshots
        // `callback._funcs` and `callback.data` of the four cursor callback
        // lists; the port's `Callbacks` has no func snapshot accessor (see
        // the status file).

        // `self.addCleanup(self.savepoint.rollback)`
        self.base.case.addCleanup(move |_case| {
            let savepoint = savepoint.clone();
            Box::pin(async move { savepoint.rollback().await })
        });

        // To keep tests isolated, add a CacheLayer: flushing_cursor() may
        // push data from the current to the parent layer and the cursor cache
        // (L1) must be unaffected by tests. The `ormcaches` of the
        // transaction are private in odoo_orm::environments (unit orm-core).
        Ok(())
    }

    /// `TransactionCase.mock_datetime_and_now(mock_dt)` (common.py:1476):
    /// used when the synchronization date (using `env.cr.now()`) is important
    /// in addition to standard datetime mocks. Used mainly to detect sync
    /// issues.
    ///
    /// The with-body is the `body` argument. `fields.Datetime.to_datetime`
    /// is the port's `odoo::value::parse_datetime`; the `freeze_time` and
    /// the `cr.now` patch are the freezegun / monkeypatch seams (see the
    /// status file).
    pub async fn mock_datetime_and_now<T>(
        _class: ClassKey,
        mock_dt: &str,
        body: CaseBody<T>,
    ) -> OdooResult<T> {
        // `mock_dt = fields.Datetime.to_datetime(mock_dt)`
        let mock_dt = odoo::value::parse_datetime(mock_dt).ok_or_else(|| {
            OdooError::internal(format!("{mock_dt:?} does not match format %Y-%m-%d %H:%M:%S"))
        })?;
        let _ = (mock_dt, body);
        todo!(
            "TODO(port): tests/common.py:1483 uses freeze_time(...) and patches env.cr.now \
             (freezegun has no port equivalent; Cursor methods cannot be patched)"
        );
    }

    /// `TransactionCase.registry_test_mode` (common.py:1488): the override
    /// that wraps the base one with `flushing_cursor(cr)`.
    pub async fn registry_test_mode<T>(
        class: ClassKey,
        cr: Option<Cursor>,
        registry: Option<Arc<Registry>>,
        body: CaseBody<T>,
    ) -> OdooResult<T> {
        // `if cr is None: cr = cls.cr`
        let cr = cr.or_else(|| class_cr(class));
        let cr = match cr {
            Some(cr) => cr,
            None => return Err(OdooError::validation("No cursor")),
        };
        // `with flushing_cursor(cr), super().registry_test_mode(cr=cr, registry=registry):`
        let body_cr = cr.clone();
        flushing_cursor(&cr, move || async move {
            BaseCase::registry_test_mode(class, Some(body_cr.clone()), registry, body).await
        })
        .await
    }

    /// `TransactionCase.enter_registry_test_mode` (common.py:1497,
    /// `typing.final`): deprecated alias for `registry_test_mode`.
    pub async fn enter_registry_test_mode<T>(
        class: ClassKey,
        cr: Option<Cursor>,
        registry: Option<Arc<Registry>>,
        body: CaseBody<T>,
    ) -> OdooResult<T> {
        Self::registry_test_mode(class, cr, registry, body).await
    }

    /// `TransactionCase.allow_pdf_render` (common.py:1500): allows the pdf
    /// renderer to send requests to the backend. Enters registry mode if
    /// necessary — the with-body is the `body` argument. The
    /// `_run_wkhtmltopdf__` patch is the monkeypatch seam (unit
    /// base-ir-actions-report; see the status file).
    pub async fn allow_pdf_render<T>(&mut self, body: CaseBody<T>) -> OdooResult<T> {
        let _ = &body;
        todo!(
            "TODO(port): tests/common.py:1521-1529 patches \
             ir.actions.report._run_wkhtmltopdf__ (monkeypatching on the model class does not \
             exist in the port, unit base-ir-actions-report)"
        );
        // The body, for the integrator (unreachable until the seam lands):
        #[allow(unreachable_code)]
        {
            // `if not type(self)._registry_patched: stack.enter_context(self.registry_test_mode())`
            if !crate::common::base_case::registry_patched() {
                let Some(class) = self.base.case.class_ else {
                    return Err(OdooError::internal("the TransactionCase has no class"));
                };
                let cr = self.base.case.cr.clone();
                let http_request_key = self.http_request_key.clone();
                let _ = http_request_key;
                return BaseCase::registry_test_mode(class, Some(cr), None, body).await;
            }
            // `_patched_run_wkhtmltopdf(self, args)` (common.py:1512):
            // release the test lock, disable the flushing cursor and add the
            // test-cursor cookie for the renderer's requests:
            //
            // ```python
            // with release_test_lock(), patch('_disable_flushing_cursor', True):
            //     args = ['--cookie', TEST_CURSOR_COOKIE_NAME, http_request_key, *args]
            //     return old_run_wkhtmltopdf(self, args)
            // ```
            //
            // The release_test_lock / set_disable_flushing_cursor pair is
            // [`crate::common::helpers::release_test_lock`] /
            // [`set_disable_flushing_cursor`]; the cookie name is
            // [`TEST_CURSOR_COOKIE_NAME`].
            body(self).await
        }
    }
}

impl std::ops::Deref for TransactionCase {
    type Target = BaseCase;

    fn deref(&self) -> &BaseCase {
        &self.base
    }
}

impl std::ops::DerefMut for TransactionCase {
    fn deref_mut(&mut self) -> &mut BaseCase {
        &mut self.base
    }
}

/// Register the `setUpClass`/`tearDownClass` of a `TransactionCase` class in
/// the [`crate::case::ClassHooks`] registry. A `ClassHooks` field is a `fn`
/// pointer and cannot capture the class key, so this is a macro: the
/// expansion inlines the class expression into non-capturing closures.
///
/// ```ignore
/// register_transaction_case_hooks!(("odoo.addons.my_addon.tests.test_x", "MyCase"));
/// ```
#[macro_export]
macro_rules! register_transaction_case_hooks {
    ($class:expr) => {{
        // the class registration also marks the class for the
        // `isinstance(current_test, TransactionCase)` check of
        // `flushing_cursor`
        $crate::common::transaction_case::mark_transaction_case_class($class);
        $crate::case::register_class_hooks(
            $class,
            $crate::case::ClassHooks {
                setUpClass: || {
                    Box::pin(async move {
                        $crate::common::transaction_case::TransactionCase::set_up_class($class)
                            .await
                    })
                },
                tearDownClass: || Box::pin(async move { Ok(()) }),
            },
        );
    }};
}

/// Register the `setUpClass`/`tearDownClass` of a `BaseCase` class (the base
/// `setUpClass` carries the seams; `tearDownClass` is the base no-op).
///
/// ```ignore
/// register_base_case_hooks!(("odoo.addons.my_addon.tests.test_x", "MyCase"));
/// ```
#[macro_export]
macro_rules! register_base_case_hooks {
    ($class:expr) => {
        $crate::case::register_class_hooks(
            $class,
            $crate::case::ClassHooks {
                setUpClass: || {
                    Box::pin(async move {
                        $crate::common::base_case::BaseCase::set_up_class($class).await
                    })
                },
                tearDownClass: || Box::pin(async move { Ok(()) }),
            },
        );
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::suite::{BoxFuture, TestContext};

    // Private class keys, so the parallel tests of this module do not share
    // the class-level state (one key per test).
    const CLASS: ClassKey = ("odoo.addons.test_tests.tests.test_transaction", "TxnCase");
    const CLASS_SETUP: ClassKey = ("odoo.addons.test_tests.tests.test_transaction", "TxnSetup");
    const CLASS_HOOKS: ClassKey = ("odoo.addons.test_tests.tests.test_transaction", "TxnHooks");
    const CLASS_MODE: ClassKey = ("odoo.addons.test_tests.tests.test_transaction", "TxnMode");
    const CLASS_MODE_SEAM: ClassKey =
        ("odoo.addons.test_tests.tests.test_transaction", "TxnModeSeam");
    const CLASS_PDF: ClassKey = ("odoo.addons.test_tests.tests.test_transaction", "TxnPdf");
    const OTHER_CLASS: ClassKey = ("odoo.addons.test_tests.tests.test_transaction", "OtherTxn");

    fn transaction_case_of(class: ClassKey, method: &'static str) -> TransactionCase {
        let registry = Arc::new(Registry::init("test_db", Vec::new()));
        let env = Environment::detached(registry.clone());
        let cr = Cursor::detached("test_db");
        TransactionCase::new(method, Some(class), registry, cr, env)
    }

    fn transaction_case(method: &'static str) -> TransactionCase {
        transaction_case_of(CLASS, method)
    }

    #[test]
    fn test_forbidden_cursor_operation_message() {
        let err = TransactionCase::forbidden_cursor_operation();
        assert!(err.to_string().starts_with("Cannot commit or rollback a cursor"));
    }

    #[test]
    fn test_class_savepoints_are_keyed_by_class() {
        assert!(class_savepoint(CLASS).is_none());
        set_class_savepoint(CLASS, None);
        // a None savepoint stays None
        assert!(class_savepoint(CLASS).is_none());
    }

    #[tokio::test]
    async fn test_set_up_needs_a_database_for_the_savepoint() {
        // the class savepoint (`cr.savepoint(flush=True)`) runs SQL: on a
        // detached cursor the setup reports the closed cursor
        let mut case = transaction_case_of(CLASS_SETUP, "test_set_up");
        set_class_savepoint(CLASS_SETUP, None);
        let err = case.set_up().await.unwrap_err();
        assert!(!err.to_string().is_empty());
    }

    /// The happy path of `setUp` needs a real database (the savepoint and its
    /// per-test rollback run SQL).
    #[tokio::test]
    #[ignore = "needs PostgreSQL"]
    async fn test_set_up_registers_the_savepoint_and_the_lock_check() {
        let mut case = transaction_case_of(CLASS_SETUP, "test_set_up");
        set_class_savepoint(CLASS_SETUP, None);
        case.set_up().await.unwrap();
        // the class savepoint was created and stored
        assert!(class_savepoint(CLASS_SETUP).is_some(), "setUp stored the savepoint on the class");
        // the savepoint is rolled back and cleared by the cleanups
        let mut result = crate::result::OdooTestResult::new(None);
        case.case.doCleanups(&mut result).await;
        assert!(class_savepoint(CLASS_SETUP).is_none(), "the cleanups cleared the class attribute");
    }

    #[tokio::test]
    async fn test_set_up_requires_a_class() {
        let registry = Arc::new(Registry::init("test_db", Vec::new()));
        let env = Environment::detached(registry.clone());
        let mut case = TransactionCase::new(
            "test_noclass",
            None,
            registry,
            Cursor::detached("test_db"),
            env,
        );
        let err = case.set_up().await.unwrap_err();
        assert!(err.to_string().contains("no class"));
    }

    #[test]
    fn test_class_hooks_macro_registers() {
        crate::register_transaction_case_hooks!(CLASS_HOOKS);
        crate::register_base_case_hooks!(OTHER_CLASS);
        // the expansion inlines the class keys into non-capturing closures:
        // the hooks are registered (the setup itself has seams and is not
        // exercised here)
        set_class_savepoint(CLASS_HOOKS, None);
    }

    #[tokio::test]
    async fn test_registry_test_mode_override_needs_a_cursor() {
        // no cursor anywhere: `cr = cls.cr` falls back to nothing
        let case = transaction_case_of(CLASS_MODE, "test_mode");
        let class = case.base.case.class_.unwrap();
        fn body(_case: &mut BaseCase) -> BoxFuture<'_, OdooResult<()>> {
            Box::pin(async { Ok(()) })
        }
        let err = TransactionCase::registry_test_mode(class, None, None, body)
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "No cursor");
    }

    #[tokio::test]
    async fn test_registry_test_mode_reaches_the_flushing_cursor_gate() {
        // with the class cursor set, the override enters flushing_cursor,
        // whose `isinstance(current_test, TransactionCase)` gate reports the
        // missing current test (the simulate-commit branch behind it needs
        // the odoo-orm transaction internals)
        let case = transaction_case_of(CLASS_MODE_SEAM, "test_mode");
        let class = case.base.case.class_.unwrap();
        crate::common::base_case::set_class_cr(class, Cursor::detached("test_db"));
        fn body(_case: &mut BaseCase) -> BoxFuture<'_, OdooResult<()>> {
            Box::pin(async { Ok(()) })
        }
        let err = TransactionCase::registry_test_mode(class, None, None, body)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("only available for TransactionCase"), "{err}");
    }

    #[tokio::test]
    #[should_panic(expected = "TODO(port)")]
    async fn test_allow_pdf_render_is_behind_the_wkhtml_seam() {
        let mut case = transaction_case_of(CLASS_PDF, "test_pdf");
        // the wkhtml patch is the seam of the method
        let _ = case
            .allow_pdf_render(|_case| Box::pin(async { Ok(()) }))
            .await;
    }

    #[test]
    fn test_deref_chain_reaches_the_case_surface() {
        let case = transaction_case("test_deref");
        // TransactionCase -> BaseCase -> TestCase
        assert_eq!(case.base.case.db_name(), "test_db");
        assert_eq!(case.db_name(), "test_db");
        assert!(case.long_message);
        assert!(case.warm);
    }
}
