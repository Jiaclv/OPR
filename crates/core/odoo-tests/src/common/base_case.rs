//! Port of `odoo/tests/common.py` L565-1184 (unit: tests-common): `DummyRLock`
//! and `BaseCase`, the TestCase subclass for Odoo-specific code.
//!
//! Python inherits `BaseCase` from `unittest.TestCase`; the port composes —
//! a [`BaseCase`] owns the ported `unittest` machinery as its `case` field
//! ([`crate::case::TestCase`]) and `Deref` chains the call surface. The
//! class attributes Python keeps on the class object (`_registry_patched`,
//! `_registry_readonly_enabled`, `test_cursor_lock_timeout`) are
//! process-global statics here, like `case.rs`'s `ClassState`.
//!
//! The `registry` / `cr` / `env` attributes the Python expects the
//! subclasses to initialize are the constructor arguments of
//! [`crate::case::TestCase`] (see the status file, "For the integrator").

// The unittest API keeps its camelCase names (`assertQueryCount`,
// `enterContext`, ...), like case.rs and result.rs.
#![allow(non_snake_case)]

use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use indexmap::IndexMap;
use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_orm::environments::Environment;
use odoo_orm::fields::{FieldArgs, FieldDef, FieldType};
use odoo_orm::identifiers::Id;
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;
use odoo_tools::xml_utils::tree::XmlNode;

use crate::case::{self, ClassKey, ExpectedException};
use crate::common::helpers::{
    _enter_context, _normalize_arch_for_assert, registry_test_lock, ContextManager, TARGET,
};
use crate::common::matchers::Approx;
use crate::result::OdooTestResult;
use crate::suite::{BoxFuture, Test};

/// `BaseCase._registry_patched` (class attribute): the registry is patched
/// for test mode at most once.
static REGISTRY_PATCHED: AtomicBool = AtomicBool::new(false);

/// `BaseCase._registry_readonly_enabled` (class attribute).
static REGISTRY_READONLY_ENABLED: AtomicBool = AtomicBool::new(true);

/// `cls._registry_patched`.
pub fn registry_patched() -> bool {
    REGISTRY_PATCHED.load(Ordering::SeqCst)
}

/// `cls._registry_patched = ...` (the flag the
/// `patch.object(cls, '_registry_patched', True)` of `registry_test_mode`
/// guards).
pub fn set_registry_patched(patched: bool) {
    REGISTRY_PATCHED.store(patched, Ordering::SeqCst);
}

/// `BaseCase.test_cursor_lock_timeout` (class attribute:
/// `3600 if DISABLE_TIMEOUTS else 20`), in seconds.
pub fn test_cursor_lock_timeout() -> Duration {
    Duration::from_secs(if *crate::common::helpers::DISABLE_TIMEOUTS { 3600 } else { 20 })
}

/// The per-class resources Python keeps on the class object
/// (`cls.registry` / `cls.cr` / `cls.env`, set by `TransactionCase.setUpClass`
/// and read by `registry_test_mode` when its arguments are `None`, and by the
/// suite runner when it builds the per-test instances).
#[derive(Default)]
struct ClassResources {
    registry: Option<Arc<Registry>>,
    cr: Option<Cursor>,
    env: Option<Environment>,
}

static CLASS_RESOURCES: LazyLock<Mutex<std::collections::HashMap<ClassKey, ClassResources>>> =
    LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

fn with_class_resources<T>(class: ClassKey, f: impl FnOnce(&mut ClassResources) -> T) -> T {
    let mut resources = CLASS_RESOURCES.lock().unwrap_or_else(|p| p.into_inner());
    f(resources.entry(class).or_default())
}

/// `cls.registry = registry` (what `TransactionCase.setUpClass` stores).
pub fn set_class_registry(class: ClassKey, registry: Arc<Registry>) {
    with_class_resources(class, |resources| resources.registry = Some(registry));
}

/// `cls.registry` (the `registry=None` default of `registry_test_mode`).
pub fn class_registry(class: ClassKey) -> Option<Arc<Registry>> {
    with_class_resources(class, |resources| resources.registry.clone())
}

/// `cls.cr = cr` (what `TransactionCase.setUpClass` stores).
pub fn set_class_cr(class: ClassKey, cr: Cursor) {
    with_class_resources(class, |resources| resources.cr = Some(cr));
}

/// `cls.cr` (the `cr=None` default of `registry_test_mode`).
pub fn class_cr(class: ClassKey) -> Option<Cursor> {
    with_class_resources(class, |resources| resources.cr.clone())
}

/// `cls.env = api.Environment(cls.cr, api.SUPERUSER_ID, {})` (what
/// `TransactionCase.setUpClass` stores; the suite runner passes it to the
/// per-test instances).
pub fn set_class_env(class: ClassKey, env: Environment) {
    with_class_resources(class, |resources| resources.env = Some(env));
}

/// `cls.env`.
pub fn class_env(class: ClassKey) -> Option<Environment> {
    with_class_resources(class, |resources| resources.env.clone())
}

/// `BaseCase.__init_subclass__` (common.py:597): assigns the default test
/// tags ``standard`` and ``post_install`` to test cases not having them.
/// Also sets a completely unnecessary ``test_module`` attribute.
///
/// The port keeps tags on the [`crate::suite::TestEntry`]; these are the
/// helpers an addon's `tests()` builder applies.
pub const DEFAULT_TEST_TAGS: [&str; 2] = ["standard", "post_install"];

/// The `getattr(cls, 'test_tags', None) is None` branch of
/// `__init_subclass__`: the default tags for a module under
/// `odoo.addons.` (`None` — the caller keeps its own tags — outside).
pub fn default_test_tags(module_path: &str) -> Option<Vec<String>> {
    module_path
        .starts_with("odoo.addons.")
        .then(|| DEFAULT_TEST_TAGS.iter().map(|tag| tag.to_string()).collect())
}

/// The `cls.test_module = cls.__module__.split('.')[2]` of
/// `__init_subclass__`.
pub fn test_module_of(module_path: &str) -> Option<&str> {
    module_path
        .starts_with("odoo.addons.")
        .then(|| module_path.split('.').nth(2))
        .flatten()
}

/// `DummyRLock` (common.py:565): dummy reentrant lock, to be used while
/// running rpc and js tests.
#[derive(Default, Debug)]
pub struct DummyRLock;

impl DummyRLock {
    /// `DummyRLock.acquire()`.
    pub fn acquire(&self) {}

    /// `DummyRLock.release()`.
    pub fn release(&self) {}

    /// `with lock:` — the context-manager form as a scoped guard
    /// (`__enter__` acquires, `Drop` releases).
    pub fn acquire_guard(&self) -> DummyRLockGuard<'_> {
        self.acquire();
        DummyRLockGuard { lock: self }
    }
}

/// The `__exit__` of `DummyRLock`.
pub struct DummyRLockGuard<'a> {
    lock: &'a DummyRLock,
}

impl Drop for DummyRLockGuard<'_> {
    fn drop(&mut self) {
        self.lock.release();
    }
}

/// The body of a `with self.<context manager>():` block, on the
/// [`BaseCase`] (the port of the Python with-statement — see the status
/// file). The context-manager methods take the generic
/// `impl for<'a> FnOnce(&'a mut BaseCase) -> BoxFuture<'a, OdooResult<T>>`
/// bound instead (a `CaseBody` fn pointer satisfies it, and the managers can
/// wrap the body in their own closures).
pub type CaseBody<T> = for<'a> fn(&'a mut BaseCase) -> BoxFuture<'a, OdooResult<T>>;

/// `BaseCase` (common.py:580): subclass of TestCase for Odoo-specific code.
/// This class is abstract and expects `registry`, `cr` and `env` to be
/// initialized — the constructor arguments of the composed
/// [`crate::case::TestCase`] in the port.
pub struct BaseCase {
    /// the inherited `unittest.TestCase` machinery.
    pub case: crate::case::TestCase,
    /// `BaseCase.longMessage = True` — more verbose error message by default
    /// (https://www.odoo.com/r/Vmh).
    pub long_message: bool,
    /// `BaseCase.warm = True` — False during warm-up phase (see
    /// [`crate::common::decorators::warmup`]).
    pub warm: bool,
    /// `self.http_request_key` — set by `setUp`.
    pub http_request_key: String,
    /// `self.http_request_allow_all` — set by `setUp`.
    pub http_request_allow_all: bool,
    /// `self.profile_session` — created lazily by [`BaseCase::profile`].
    pub profile_session: Option<String>,
}

impl BaseCase {
    /// `BaseCase.__init__(self, methodName='runTest')`: wrap the TestCase
    /// machinery. (The Python registers `assertTreesEqual` as the equality
    /// function of lxml elements; the port's equality table is keyed by
    /// `Value` variants and XML trees are not `Value`s — the trees are
    /// compared through `assertXMLEqual` instead, see the status file.)
    /// The `test_tags` union with `get_method_additional_tags` happens where
    /// the [`crate::suite::TestEntry`] is built (the port keeps tags there).
    pub fn from_case(case: crate::case::TestCase) -> BaseCase {
        BaseCase {
            case,
            long_message: true,
            warm: true,
            http_request_key: String::new(),
            http_request_allow_all: false,
            profile_session: None,
        }
    }

    /// `BaseCase.__init__` from the TestCase constructor arguments.
    pub fn new(
        method_name: &'static str,
        class_: Option<ClassKey>,
        registry: Arc<Registry>,
        cr: Cursor,
        env: Environment,
    ) -> BaseCase {
        BaseCase::from_case(crate::case::TestCase::new(method_name, class_, registry, cr, env))
    }

    /// `BaseCase.setUpClass` (common.py:633): the class-level setup.
    ///
    /// Two parts of the Python have no port equivalent (see the status
    /// file): the psutil sweep of the leftover child processes
    /// (common.py:635-641 — psutil is not a dependency of this crate) and
    /// the unittest.mock patcher sweep (common.py:644-648). The
    /// `Session.send` patch (common.py:650-660) is unconditional here: the
    /// port has no session object to patch, and every outgoing request of
    /// the test framework goes through [`BaseCase::_request_handler`]
    /// already. The `Registry.new` patch (common.py:666) needs a test flag
    /// on odoo_orm's `Registry::new` ([`forbidden_registry_new`] is the
    /// guard it would call).
    pub async fn set_up_class(_class: ClassKey) -> OdooResult<()> {
        // `cls.addClassCleanup(check_remaining_processes)` — the psutil
        // sweep is not ported (see the status file, Deviations).
        //
        // `cls.addClassCleanup(check_remaining_patchers)` — the
        // unittest.mock `_patch._active_patches` sweep: no mock machinery in
        // the port (see the status file, Dropped).
        //
        // `super().setUpClass()` — the base TestCase's setUpClass is the
        // no-op of case.rs (no hook registered for this class).
        //
        // `if 'standard' in cls.test_tags or 'click_all' in cls.test_tags:`
        // patch requests.sessions.Session.send with `cls._request_handler` —
        // unconditional in the port (see the docstring above).
        //
        // `cls.startClassPatcher(patch.object(Registry, 'new', forbidden))`
        // — associated functions cannot be patched in Rust; the guard is
        // [`forbidden_registry_new`] until odoo_orm grows a test flag (see
        // the status file).
        Ok(())
    }

    /// The `forbidden` function `setUpClass` patches `Registry.new` with:
    /// "cannot call Registry.new during testing". The port cannot patch
    /// associated functions — this helper is what an odoo_orm-side test flag
    /// would call (see the status file, "For the integrator").
    pub fn forbidden_registry_new() -> OdooResult<Registry> {
        Err(OdooError::internal("cannot call Registry.new during testing"))
    }

    /// `BaseCase._request_handler(s, r, /, **kw)` (common.py:616): the
    /// `requests.Session.send` replacement that allows the localhost and
    /// `file:` requests and blocks the others with `BlockedRequest`.
    ///
    /// Python patches `requests.sessions.Session.send` with this classmethod
    /// in `setUpClass` (for the `standard`/`click_all` classes); the port has
    /// no global session object to patch — every outgoing request of the test
    /// framework goes through the mock stack, whose fallback IS this handler
    /// (`Opener::real_send` calls it below the mocks, the same delegation
    /// `_super_send` had). The `timeout` travels with the request in the port
    /// (the `**kw` of the Python).
    // (a classmethod on the Python side; the port needs no receiver)
    #[allow(non_snake_case)]
    pub async fn _request_handler(
        request: crate::common_http::mock_client::PreparedRequest,
        timeout: Option<f64>,
        allow_redirects: bool,
    ) -> OdooResult<crate::common_http::mock_client::MockResponse> {
        use crate::common::helpers::HOST;
        use crate::common_http::opener::Opener;
        use crate::common_http::url_utils::urlsplit;

        // `url = urlsplit(r.url)`; `timeout = kw.get('timeout')`
        let url = urlsplit(&request.url);
        let hostname = url.hostname();
        let mut timeout = timeout;
        if let Some(value) = timeout {
            if value < 10.0 {
                // `_logger.getChild('requests')` — the target below the
                // module's.
                log::info!(
                    target: "odoo.tests.common.requests",
                    "request {} with timeout {} increased to 10s during tests",
                    hostname, value,
                );
                timeout = Some(10.0);
            }
        }
        // `if url.hostname in (HOST, 'localhost'): return _super_send(s, r, **kw)`
        if hostname == HOST || hostname == "localhost" {
            return Opener::wire_send(request, timeout, allow_redirects).await;
        }
        // `if url.scheme == 'file': return _super_send(s, r, **kw)`
        if url.scheme == "file" {
            return Opener::wire_send(request, timeout, allow_redirects).await;
        }
        log::info!(
            target: "odoo.tests.common.requests",
            "Blocking un-mocked external HTTP request {} {}",
            request.method, request.url,
        );
        // `raise BlockedRequest(f"External requests verboten (was {r.method} {r.url})")`
        Err(crate::common_http::mock_client::BlockedRequest(format!(
            "External requests verboten (was {} {})",
            request.method, request.url,
        )).into())
    }

    /// `BaseCase.setUp` (common.py:668): reset the http-request state. The
    /// reset is mirrored into the current-test snapshot — the request
    /// threads read `current_test.http_request_key` from it (the Python
    /// reads the attribute of the live instance).
    pub async fn set_up(&mut self) -> OdooResult<()> {
        self.case.set_up().await?;
        self.http_request_key = String::new();
        self.http_request_allow_all = false;
        if let Some(current) = crate::common::helpers::current_test() {
            if current.id == self.case.id {
                *current.http_request_key.lock().unwrap_or_else(|p| p.into_inner()) = String::new();
                current.http_request_allow_all.store(false, Ordering::SeqCst);
            }
        }
        Ok(())
    }

    /// `BaseCase.cursor` (common.py:673).
    pub async fn cursor(&self) -> OdooResult<Cursor> {
        self.case.registry.cursor(false).await
    }

    /// `BaseCase.uid` (property): get the current uid.
    pub fn uid(&self) -> i64 {
        self.case.env.uid()
    }

    /// `BaseCase.uid` (setter): set the uid by changing the test's
    /// environment, and make it the transaction's default one.
    pub fn set_uid(&mut self, user: i64) -> OdooResult<()> {
        // `self.env = self.env(user=user)`
        self.case.env = self.case.env.derived(Some(user), None, None)?;
        // `self.env.transaction.default_env = self.env`
        let env = self.case.env.clone();
        self.case.env.transaction().set_default_env(&env);
        Ok(())
    }

    /// `BaseCase.ref` (common.py:688): returns the database ID for the
    /// provided external identifier, shortcut for `_xmlid_lookup`. (`ref` is
    /// a Rust keyword; the port appends the underscore, like
    /// `Environment::ref_`.)
    ///
    /// :param xid: fully-qualified external identifier, `module.identifier`
    /// :raise: ValueError if not found
    /// :returns: the registered id
    pub async fn ref_(&self, xid: &str) -> OdooResult<Id> {
        Ok(self.browse_ref(xid).await?.id()?)
    }

    /// `BaseCase.browse_ref` (common.py:699): returns a record object for the
    /// provided external identifier.
    ///
    /// :param xid: fully-qualified external identifier, `module.identifier`
    /// :raise: ValueError if not found
    /// :returns: the record
    pub async fn browse_ref(&self, xid: &str) -> OdooResult<Records> {
        // `assert "." in xid, "this method requires a fully qualified
        // parameter, ..."` — an AssertionError is the failureException
        // (a Validation error here, like case.rs).
        if !xid.contains('.') {
            return Err(self.fail(
                "this method requires a fully qualified parameter, in the following form: 'module.identifier'",
            ));
        }
        // `self.env.ref(xid)` — raise_if_not_found defaults to True
        // (ValueError → internal error, like the porting guide maps it).
        self.case
            .env
            .ref_(xid, true)
            .await?
            .ok_or_else(|| OdooError::internal(format!("External ID not found: {xid}")))
    }

    /// `BaseCase.enterContext` (common.py:735): enters the supplied context
    /// manager; if successful, also adds its `__exit__` as a cleanup and
    /// returns the entered manager. (The `TestCase.addCleanup` cleanup
    /// closures must be `Sync`; the `FnOnce` cleanup is parked behind a
    /// `Mutex`.)
    pub fn enterContext<M: ContextManager>(&mut self, cm: Arc<M>) -> OdooResult<Arc<M>> {
        let parked: Arc<Mutex<Option<case::ClassCleanupFn>>> =
            Arc::new(Mutex::new(None));
        _enter_context(cm, move |cleanup| {
            *parked.lock().unwrap_or_else(|p| p.into_inner()) = Some(cleanup);
            let parked = Arc::clone(&parked);
            self.case.addCleanup(move |_case| {
                let parked = Arc::clone(&parked);
                Box::pin(async move {
                    let cleanup = parked.lock().unwrap_or_else(|p| p.into_inner()).take();
                    if let Some(cleanup) = cleanup {
                        cleanup().await?;
                    }
                    Ok(())
                })
            })
        })
    }

    /// `BaseCase.enterClassContext` (common.py:743): same as
    /// `enterContext`, but class-wide.
    pub fn enterClassContext<M: ContextManager>(class: ClassKey, cm: Arc<M>) -> OdooResult<Arc<M>> {
        _enter_context(cm, |cleanup| case::addClassCleanup(class, cleanup))
    }

    /// `BaseCase.with_user(login)` (common.py:748): change user for a given
    /// test, like `with self.with_user() ...` — the with-body is the `body`
    /// argument, the user is restored after it (whatever its outcome).
    pub async fn with_user<T>(
        &mut self,
        login: &str,
        body: impl for<'a> FnOnce(&'a mut BaseCase) -> BoxFuture<'a, OdooResult<T>> + Send,
    ) -> OdooResult<T> {
        let old_uid = self.uid();
        let old_env = self.case.env.clone();
        let result = {
            // `user = self.env['res.users'].sudo().search([('login', '=', login)], order='login')`
            let user = self
                .case
                .env
                .model("res.users")
                .sudo(true)
                .search(&v!([v!(["login", "=", login])]), 0, None, Some("login"))
                .await?;
            // `assert user, "Login %s not found" % login`
            if user.is_empty() {
                return Err(self.fail(format!("Login {login} not found")));
            }
            // switch user (`self.uid = user.id` — the uid setter)
            let uid = match user.id()? {
                Id::Db(id) => id,
                Id::New(_) => return Err(OdooError::internal("int(NewId) is not possible")),
            };
            self.set_uid(uid)?;
            body(self).await
        };
        // finally: back
        self.case.env = old_env;
        let _ = old_uid;
        result
    }

    /// `BaseCase.debug_mode` (common.py:765): enable the effects of debug
    /// mode (in particular for group ``base.group_no_one``) — the with-body
    /// is the `body` argument.
    ///
    /// The Python builds a `Mock` request and binds it to
    /// `odoo.http.request_var`; the port builds a real
    /// `odoo_http::requestlib::Request` carrying the same fields
    /// (`db`, `env`, `session` with `debug='1'` — the readers cannot tell a
    /// Mock from a real request, see the status file) and scopes it with
    /// `odoo_http::root::with_request` (the task-local of `request_var`):
    /// the scope restores the previous state, which is the
    /// `request_var.reset(reset_req)` of the `finally` (the
    /// 'Wrong request stack cleanup.' check has no way to fail under the
    /// scope form).
    pub async fn debug_mode<T>(
        &mut self,
        body: impl for<'a> FnOnce(&'a mut BaseCase) -> BoxFuture<'a, OdooResult<T>> + Send,
    ) -> OdooResult<T> {
        use odoo_http::session::Session;

        // `request = Mock(httprequest=Mock(host='localhost'), db=...,
        //  env=..., session=DotDict(get_default_session(), debug='1', sid=''))`
        let http = http::Request::builder()
            .method(http::Method::GET)
            .uri("/")
            .body(bytes::Bytes::new())
            .map_err(|e| OdooError::internal(e.to_string()))?;
        let request = odoo_http::requestlib::Request::from_http(http, None);
        request.set_db(self.case.cr.dbname().to_string());
        request.set_env(self.case.env.clone());
        let mut session_data = odoo_http::session::get_default_session();
        session_data.insert("debug".to_string(), Value::from("1"));
        session_data.insert("sid".to_string(), Value::from(""));
        request.set_session(Session::new(session_data, "", true));

        // `self.env.flush_all(); self.env.invalidate_all()`
        self.case.env.flush_all().await?;
        self.case.env.invalidate_all(true).await?;
        // `reset_req = request_var.set(request); yield; ...` — the scope form
        let result = odoo_http::root::with_request(request, body(self)).await;
        if result.is_ok() {
            self.case.env.flush_all().await?;
            self.case.env.invalidate_all(true).await?;
        }
        result
    }

    /// `BaseCase._raisesContext` (common.py:789): context manager that clears
    /// the environment upon failure — the savepoint around an `assertRaises`
    /// body, rolled back when the assert does not catch the exception.
    async fn _raises_context(
        &mut self,
        expected_exception: ExpectedException,
        expected_regex: Option<&regex::Regex>,
        callable: impl for<'a> FnOnce(&'a mut BaseCase) -> BoxFuture<'a, OdooResult<()>> + Send,
    ) -> OdooResult<OdooError> {
        // `with ExitStack() as init: if self.env: init.enter_context(self.env.cr.savepoint())`
        let mut savepoint = match self.case.env.cr_opt().cloned() {
            Some(cr) => {
                let sp = cr.savepoint(true).await?;
                // `clear_cache = issubclass(expected_exception, AccessError)`
                let clear_cache = expected_exception.matches(&OdooError::access(""));
                if clear_cache {
                    // When checking for an `AccessError`, the cache is
                    // cleared before executing the code. This avoids cache
                    // pollution issues and ensures that access are
                    // re-evaluated correctly.
                    self.case.env.transaction().clear()?;
                }
                Some(sp)
            }
            None => None,
        };
        // the `super().assertRaises` guard of the Python (case.rs's, spelled
        // out here because the callable runs on the BaseCase): the caught
        // exception is the `Ok` value, anything else propagates
        let outcome = match callable(self).await {
            Err(err) if expected_exception.matches(&err) => {
                // `assertRaisesRegex` checks the pattern on the caught
                // exception; a mismatch raises the failureException, which
                // propagates (the savepoint is rolled back), like the Python
                if let Some(regex) = expected_regex {
                    if !regex.is_match(&err.to_string()) {
                        let failure = self.fail("Regex did not match");
                        if let Some(savepoint) = savepoint.as_mut() {
                            savepoint.close(true).await?;
                        }
                        return Err(failure);
                    }
                }
                Ok(err)
            }
            Err(err) => Err(err),
            Ok(()) => Err(self.fail(format!("{expected_exception} not raised"))),
        };
        // `inner.push(init.pop_all())`: the savepoint is unwound when the
        // assertRaises block exits with an exception (an unexpected error or
        // the "not raised" failure), released when the expected exception was
        // caught.
        if let Some(savepoint) = savepoint.as_mut() {
            let rollback = outcome.is_err();
            savepoint.close(rollback).await?;
        }
        outcome
    }

    /// `BaseCase.assertRaises(expected_exception, callable=None, ...)`
    /// (common.py:815): the callable form is this guard with the call as the
    /// body; the context-manager form is the same function returning the
    /// caught exception (the `cm.exception`). The environment is wrapped in a
    /// savepoint (see [`BaseCase::_raises_context`]).
    pub async fn assertRaises(
        &mut self,
        expected_exception: ExpectedException,
        body: impl for<'a> FnOnce(&'a mut BaseCase) -> BoxFuture<'a, OdooResult<()>> + Send,
    ) -> OdooResult<OdooError> {
        self._raises_context(expected_exception, None, body).await
    }

    /// `BaseCase.assertRaisesRegex(expected_exception, expected_regex,
    /// callable=None, ...)` (common.py:822).
    pub async fn assertRaisesRegex(
        &mut self,
        expected_exception: ExpectedException,
        expected_regex: &str,
        body: impl for<'a> FnOnce(&'a mut BaseCase) -> BoxFuture<'a, OdooResult<()>> + Send,
    ) -> OdooResult<OdooError> {
        let regex = regex::Regex::new(expected_regex)
            .map_err(|e| OdooError::internal(format!("bad expected_regex: {e}")))?;
        self._raises_context(expected_exception, Some(&regex), body).await
    }

    /// `BaseCase._patchExecute` + `BaseCase.assertQueries` (common.py:829-877):
    /// check the queries made by the current cursor. ``expected`` is a list
    /// of strings representing the expected queries being made. Query strings
    /// are matched against each other, ignoring case and whitespaces.
    /// Moreover, the substring ``"..."`` can be used as a wildcard to match
    /// anything in the corresponding actual query.
    ///
    /// The Python patches `Cursor.execute` to record the queries and
    /// `registry.unaccent` to the identity — monkeypatching does not exist in
    /// the port (it needs a query-recording hook on `Cursor`, see the status
    /// file). The `QueryLike` comparisons the check is made with are ported
    /// and tested in [`crate::common::matchers`].
    pub async fn assertQueries<T>(
        &mut self,
        expected: Vec<String>,
        flush: bool,
        body: impl for<'a> FnOnce(&'a mut BaseCase) -> BoxFuture<'a, OdooResult<T>> + Send,
    ) -> OdooResult<T> {
        let _ = (expected, flush, body);
        todo!(
            "TODO(port): tests/common.py:829 patches Cursor.execute and registry.unaccent to \
             record the actual queries (no monkeypatching in the port; needs a query-recording \
             hook on Cursor, unit odoo base crate)"
        );
    }

    /// `BaseCase.assertQueryCount(default=0, flush=True, **counters)`
    /// (common.py:879): context manager that counts queries. It may be
    /// invoked either with one value, or with a set of named arguments like
    /// `login=value` (`with self.assertQueryCount(admin=3, demo=5)`).
    ///
    /// The second form is convenient when used with
    /// [`crate::common::decorators::users`].
    ///
    /// The `&mut OdooTestResult` parameter is the result the Python's
    /// `self.subTest()` reads through `self._outcome` (the same explicit
    /// shape as `TestCase::sub_test`). `patch('random.random', lambda: 1)`
    /// and the `inspect.stack()` caller info have no port equivalent (see
    /// the status file).
    pub async fn assertQueryCount<T>(
        &mut self,
        default: i64,
        counters: &Object,
        flush: bool,
        result: &mut OdooTestResult,
        body: impl for<'a> FnOnce(&'a mut BaseCase) -> BoxFuture<'a, OdooResult<T>> + Send,
    ) -> OdooResult<T> {
        if self.warm {
            // mock random in order to avoid random bus gc — no random-module
            // monkeypatch in the port (deviation, see the status file)
            let login = self.case.env.user().get("login").await?;
            let login = login.as_str().unwrap_or_default().to_string();
            let expected = counters
                .get(&login)
                .and_then(Value::to_i64)
                .unwrap_or(default);
            if flush {
                self.case.cr.flush().await?;
            }
            let count0 = odoo::sql_db::sql_counter();
            let out = body(self).await?;
            if flush {
                self.case.cr.flush().await?;
            }
            let count = (odoo::sql_db::sql_counter() - count0) as i64;
            if count != expected {
                // add some info on caller to allow semi-automatic update of
                // query count — `inspect.stack()[2]` is Python frame
                // machinery; the port reports the test description instead.
                let caller = self.case.description();
                if count > expected {
                    let msg = format!(
                        "Query count more than expected for user {login}: {count} > {expected} in {caller}"
                    );
                    // add a subtest in order to continue the test_method in
                    // case of failures
                    let err = self.fail(msg);
                    self.case
                        .sub_test(None, Object::new(), result, move |_case| {
                            Box::pin(async move { Err(err) })
                        })
                        .await;
                } else if expected != 0 && count == 0 {
                    let msg = format!(
                        "Query count did not detect any queries {login}: expected {expected} in {caller}"
                    );
                    let err = self.fail(msg);
                    self.case
                        .sub_test(None, Object::new(), result, move |_case| {
                            Box::pin(async move { Err(err) })
                        })
                        .await;
                } else {
                    // `logger = logging.getLogger(type(self).__module__)`
                    log::info!(
                        target: self.case.module_path(),
                        "Query count less than expected for user {login}: {count} < {expected} in {caller}",
                    );
                }
            }
            Ok(out)
        } else {
            // flush before and after during warmup, in order to reproduce the
            // same operations, otherwise the caches might not be ready!
            if flush {
                self.case.cr.flush().await?;
            }
            let out = body(self).await?;
            if flush {
                self.case.cr.flush().await?;
            }
            Ok(out)
        }
    }

    /// The `FieldDef` of a field of the recordset's model (`records._fields[f]`).
    fn _field_of<'a>(&self, records: &'a Records, field_name: &str) -> OdooResult<&'a FieldDef> {
        records
            .class()
            .fields
            .get(field_name)
            .ok_or_else(|| OdooError::internal(format!("KeyError: {field_name:?} (unknown field)")))
    }

    /// `records._fields[f].get_digits(record.env)` for the `Float` fields:
    /// the decimal digits of the field — a `decimal.precision` name resolves
    /// through the ORM (`odoo_orm::fields_numeric::float_get_digits`, the
    /// port of `Float.get_digits`).
    async fn _field_digits(&self, records: &Records, field: &FieldDef) -> OdooResult<Option<i64>> {
        Ok(odoo_orm::fields_numeric::float_get_digits(field, records.env())
            .await?
            .map(|(_, decimal)| decimal))
    }

    /// `records._fields[f].get_currency_field(record)`: the currency field
    /// name of a `Monetary` field (the `currency_field` parameter, default
    /// `currency_id`).
    fn _field_currency_field(field: &FieldDef) -> &str {
        match &field.args {
            FieldArgs::Monetary { currency_field: Some(name) } => name,
            _ => "currency_id",
        }
    }

    /// `BaseCase.assertRecordValues(records, expected_values, field_names)`
    /// (common.py:929): compare a recordset with a list of dictionaries
    /// representing the expected results. This method performs a comparison
    /// element by element based on their index. Then, the order of the
    /// expected values is extremely important.
    ///
    /// Note:
    /// - `None` expected values can be used for empty fields;
    /// - x2many fields are expected by ids (so the expected value should be a
    ///   `list[int]`);
    /// - many2one fields are expected by id (so the expected value should be
    ///   an `int`).
    ///
    /// `records`: the records to compare. `expected_values`: items to check
    /// the records against. `field_names`: list of fields to check during
    /// comparison — when unspecified, all expected_values must have the same
    /// keys and all are checked.
    ///
    /// The reformatted rows carry [`Approx`] cells for the float/monetary
    /// fields, which a `Value` cannot hold; the port compares the rows cell
    /// by cell and reports the reprs on failure (the Python's
    /// `difflib.unified_diff` of the `pprint.pformat` — see the status file).
    pub async fn assertRecordValues(
        &self,
        records: &Records,
        expected_values: &[Object],
        field_names: Option<&[String]>,
    ) -> OdooResult<()> {
        // `if not field_names: field_names = expected_values[0].keys() ...`
        let field_names: Vec<String> = match field_names {
            Some(names) => names.to_vec(),
            None => {
                let first = expected_values
                    .first()
                    .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?;
                let keys: Vec<String> = first.keys().cloned().collect();
                for (i, v) in expected_values.iter().enumerate() {
                    // `self.assertEqual(v.keys(), field_names, ...)` — dict
                    // keys compare as sets.
                    let same =
                        v.len() == keys.len() && v.keys().all(|k| keys.iter().any(|key| key == k));
                    if !same {
                        let expected_repr = Value::from(
                            keys.iter().map(|k| Value::from(k.as_str())).collect::<Vec<_>>(),
                        )
                        .py_repr();
                        let got_repr = Value::from(
                            v.keys().map(|k| Value::from(k.as_str())).collect::<Vec<_>>(),
                        )
                        .py_repr();
                        return Err(self.fail(crate::case::_format_message(
                            &format!("{got_repr} != {expected_repr}"),
                            &format!(
                                "All expected values must have the same keys, found differences between records 0 and {i}"
                            ),
                        )));
                    }
                }
                keys
            }
        };

        // the expected values, reformatted per field type
        let mut expected_reformatted: Vec<IndexMap<String, Cell>> = Vec::new();
        for vs in expected_values {
            let mut r: IndexMap<String, Cell> = IndexMap::new();
            for f in &field_names {
                let field = self._field_of(records, f)?;
                let value = vs.get(f).cloned().unwrap_or(null);
                let cell = match field.ty {
                    FieldType::One2many | FieldType::Many2many => {
                        // `sorted(vs[f])`
                        let mut items = value
                            .as_slice()
                            .map(<[Value]>::to_vec)
                            .unwrap_or_default();
                        items.sort_by(|a, b| a.py_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                        Cell::Value(Value::from(items))
                    }
                    FieldType::Float => {
                        let f64_value = value.to_f64().ok_or_else(|| {
                            OdooError::internal(format!("float() argument is required, got {value:?}"))
                        })?;
                        Cell::Value(Value::from(f64_value))
                    }
                    FieldType::Integer => {
                        let int_value = value.to_i64().ok_or_else(|| {
                            OdooError::internal(format!("int() argument is required, got {value:?}"))
                        })?;
                        Cell::Value(Value::from(int_value))
                    }
                    FieldType::Binary => {
                        // `bytes(vs[f])` — the port's binary value is the bytes
                        Cell::Value(value)
                    }
                    _ if value.is_null() => Cell::Value(Value::from(false)),
                    _ => Cell::Value(value),
                };
                r.insert(f.clone(), cell);
            }
            expected_reformatted.push(r);
        }

        // the records, reformatted per field type
        let mut record_reformatted: Vec<IndexMap<String, Cell>> = Vec::new();
        for record in records.iter() {
            let mut r: IndexMap<String, Cell> = IndexMap::new();
            for field_name in &field_names {
                let field = self._field_of(records, field_name)?;
                let record_value = record.get(field_name).await?;
                let cell = match field.ty {
                    FieldType::Many2one => {
                        // `record_value = record_value.id` — the port's read
                        // of a many2one is already the id (contract §6)
                        Cell::Value(record_value)
                    }
                    FieldType::One2many | FieldType::Many2many => {
                        // `sorted(record_value.ids)`
                        let mut ids = record_value.to_ids().unwrap_or_default();
                        ids.sort_unstable();
                        Cell::Value(Value::from(ids))
                    }
                    FieldType::Float => {
                        // `case odoo.fields.Float() as field if digits := field.get_digits(...)`
                        let digits = self._field_digits(records, field).await?;
                        match digits {
                            Some(digits) => Cell::Approx(Approx::new(
                                record_value.to_f64().unwrap_or(f64::NAN),
                                digits,
                                false,
                            )),
                            None => Cell::Value(record_value),
                        }
                    }
                    FieldType::Monetary => {
                        // `case odoo.fields.Monetary() as field if currency_field_name := ...`
                        let currency_field_name = Self::_field_currency_field(field);
                        let currency = record.get(currency_field_name).await?;
                        // don't round if there's no currency set
                        if currency.is_truthy() {
                            let currency_id = currency.to_id().ok_or_else(|| {
                                OdooError::internal(format!(
                                    "the currency field {currency_field_name:?} is not a many2one id"
                                ))
                            })?;
                            let currency_recs =
                                record.env().model("res.currency").browse(vec![currency_id]);
                            Cell::Approx(Approx::new(
                                record_value.to_f64().unwrap_or(f64::NAN),
                                currency_recs,
                                false,
                            ))
                        } else {
                            Cell::Value(record_value)
                        }
                    }
                    FieldType::Binary => {
                        // `record_value = record_value.content` — the port's
                        // binary value is the bytes
                        Cell::Value(record_value)
                    }
                    _ => Cell::Value(record_value),
                };
                r.insert(field_name.clone(), cell);
            }
            record_reformatted.push(r);
        }

        // `self.assertSequenceEqual(expected_reformatted, record_reformatted,
        // seq_type=list)` — element by element, in order.
        let mismatch = if expected_reformatted.len() != record_reformatted.len() {
            Some(format!(
                "List sizes differ: {} != {}",
                expected_reformatted.len(),
                record_reformatted.len()
            ))
        } else {
            let mut mismatch = None;
            for (index, (expected_row, record_row)) in
                expected_reformatted.iter().zip(&record_reformatted).enumerate()
            {
                for field_name in &field_names {
                    match (expected_row.get(field_name), record_row.get(field_name)) {
                        (Some(expected_cell), Some(record_cell)) => {
                            if !cells_eq(expected_cell, record_cell).await? {
                                mismatch = Some(format!(
                                    "First differing element {index}: field {field_name:?}: {} != {}",
                                    record_cell.py_repr(),
                                    expected_cell.py_repr(),
                                ));
                                break;
                            }
                        }
                        _ => {
                            mismatch =
                                Some(format!("element {index} is missing the field {field_name:?}"));
                            break;
                        }
                    }
                }
                if mismatch.is_some() {
                    break;
                }
            }
            mismatch
        };
        match mismatch {
            None => Ok(()),
            Some(standard) => {
                // the Python re-raises with a difflib.unified_diff of the
                // pprint.pformat of the two rows; the port reports the reprs.
                Err(self.fail(crate::case::_format_message(
                    &standard,
                    &format!(
                        "Not the expected record values:\nexpected: {}\nrecords:  {}",
                        rows_repr(&expected_reformatted),
                        rows_repr(&record_reformatted),
                    ),
                )))
            }
        }
    }

    /// `BaseCase.assertItemsEqual` (common.py:1020): "turns out this thing
    /// may not be quite as useful as we thought..." — the
    /// `assertCountEqual(a, b, msg)` of the base class: same elements,
    /// whatever the order. (unittest sorts the elements; the port compares
    /// sorted reprs, see the status file.)
    pub fn assertItemsEqual(&self, a: &Value, b: &Value, msg: &str) -> OdooResult<()> {
        let empty: Vec<Value> = Vec::new();
        let mut left: Vec<String> =
            a.as_slice().unwrap_or(&empty).iter().map(|v| v.py_repr()).collect();
        let mut right: Vec<String> =
            b.as_slice().unwrap_or(&empty).iter().map(|v| v.py_repr()).collect();
        left.sort();
        right.sort();
        if left != right {
            let standard = format!(
                "{} != {}",
                Value::from(a.as_slice().unwrap_or(&empty).to_vec()).py_repr(),
                Value::from(b.as_slice().unwrap_or(&empty).to_vec()).py_repr(),
            );
            return Err(self.fail(crate::case::_format_message(&standard, msg)));
        }
        Ok(())
    }

    /// `BaseCase.assertTreesEqual` (common.py:1023): two XML trees are equal
    /// (tag, attributes, text, tail, children). Because lxml's attrib is an
    /// ordered dict for which order is important to its own equality, even
    /// though *we* don't care, the attributes compare as sets here.
    pub fn assertTreesEqual(&self, n1: &XmlNode<'_>, n2: &XmlNode<'_>, msg: &str) -> OdooResult<()> {
        self.assert_trees_equal_nodes(Some(n1), Some(n2), msg)
    }

    /// The recursive worker of [`BaseCase::assertTreesEqual`] — the children
    /// are zipped like Python's `zip_longest` (`None` for the exhausted
    /// side).
    fn assert_trees_equal_nodes(
        &self,
        n1: Option<&XmlNode<'_>>,
        n2: Option<&XmlNode<'_>>,
        msg: &str,
    ) -> OdooResult<()> {
        // `self.assertIsNotNone(n1, msg)` / `self.assertIsNotNone(n2, msg)`
        let (Some(n1), Some(n2)) = (n1, n2) else {
            return Err(self.fail(crate::case::_format_message("unexpectedly None", msg)));
        };
        // `self.assertEqual(n1.tag, n2.tag, msg)`
        let tag1 = n1.tag().unwrap_or_default();
        let tag2 = n2.tag().unwrap_or_default();
        self.assertEqual(&Value::from(tag1.as_str()), &Value::from(tag2.as_str()), msg)?;
        // `self.assertEqual(dict(n1.attrib), dict(n2.attrib), msg)` — the
        // dicts compare order-insensitively.
        let mut attrib1 = n1.attrib();
        let mut attrib2 = n2.attrib();
        attrib1.sort();
        attrib2.sort();
        if attrib1 != attrib2 {
            let standard = format!("{attrib1:?} != {attrib2:?}");
            return Err(self.fail(crate::case::_format_message(&standard, msg)));
        }
        // `self.assertEqual((n1.text or u'').strip(), (n2.text or u'').strip(), msg)`
        let text1 = n1.text().unwrap_or_default();
        let text2 = n2.text().unwrap_or_default();
        self.assertEqual(&Value::from(text1.trim()), &Value::from(text2.trim()), msg)?;
        // `self.assertEqual((n1.tail or u'').strip(), (n2.tail or u'').strip(), msg)`
        let tail1 = n1.tail().unwrap_or_default();
        let tail2 = n2.tail().unwrap_or_default();
        self.assertEqual(&Value::from(tail1.trim()), &Value::from(tail2.trim()), msg)?;
        // `for c1, c2 in zip_longest(n1, n2): self.assertTreesEqual(c1, c2, msg)`
        let children1 = n1.element_children();
        let children2 = n2.element_children();
        let pairs = children1.len().max(children2.len());
        for index in 0..pairs {
            self.assert_trees_equal_nodes(children1.get(index), children2.get(index), msg)?;
        }
        Ok(())
    }

    /// `BaseCase._assertXMLEqual` (common.py:1036): asserts that two xmls
    /// archs are equal (normalized with `_normalize_arch_for_assert`).
    ///
    /// :param original: the xml arch to test
    /// :param expected: the xml arch of reference
    /// :param parser: which parser to use when normalizing both archs:
    ///     "xml" or "html"
    pub fn _assertXMLEqual(&self, original: &str, expected: &str, parser: &str) -> OdooResult<()> {
        // `self.maxDiff = 10000` — unittest message-length machinery.
        let original = if !original.is_empty() {
            _normalize_arch_for_assert(original, parser)?
        } else {
            original.to_string()
        };
        let expected = if !expected.is_empty() {
            _normalize_arch_for_assert(expected, parser)?
        } else {
            expected.to_string()
        };
        self.assertEqual(&Value::from(original.as_str()), &Value::from(expected.as_str()), "")
    }

    /// `BaseCase.assertXMLEqual` (common.py:1054).
    pub fn assertXMLEqual(&self, original: &str, expected: &str) -> OdooResult<()> {
        self._assertXMLEqual(original, expected, "xml")
    }

    /// `BaseCase.assertHTMLEqual` (common.py:1057).
    pub fn assertHTMLEqual(&self, original: &str, expected: &str) -> OdooResult<()> {
        self._assertXMLEqual(original, expected, "html")
    }

    /// `BaseCase.profile(description='', **kwargs)` (common.py:1060).
    pub fn profile(
        &mut self,
        description: &str,
        kwargs: Object,
    ) -> OdooResult<odoo_tools::profiler::Profiler> {
        // `test_method = getattr(self, '_testMethodName', 'Unknown test method')`
        let test_method = self.case.test_method_name;
        if self.profile_session.is_none() {
            self.profile_session = Some(odoo_tools::profiler::make_session(test_method));
        }
        let mut kwargs = kwargs;
        // `if 'db' not in kwargs: kwargs['db'] = self.env.cr.dbname`
        let db = match kwargs.shift_remove("db") {
            Some(value) => value.as_str().map(str::to_string),
            None => Some(self.case.cr.dbname().to_string()),
        };
        let disable_gc = kwargs
            .shift_remove("disable_gc")
            .map(|v| v.to_bool())
            .unwrap_or(false);
        let log = kwargs.shift_remove("log").map(|v| v.to_bool()).unwrap_or(false);
        let description = format!(
            "{} uid:{} {} {}",
            test_method,
            // `self.env.user.id` — the id of the browsed user is the uid
            self.case.env.uid(),
            if self.warm { "warm" } else { "cold" },
            description,
        );
        Ok(odoo_tools::profiler::Profiler::new(
            None,
            db,
            self.profile_session.clone(),
            Some(description),
            disable_gc,
            Some(kwargs),
            log,
        ))
    }

    /// `BaseCase.file_read(path)` (common.py:1071): read contents of a file
    /// using ``file_open``.
    pub fn file_read(path: &str) -> OdooResult<Vec<u8>> {
        // `with file_open(path, 'rb') as f: return BinaryBytes(f.read())`
        let mut file = odoo_tools::misc::file_open(path, "rb", &[], &[])?;
        let mut content = Vec::new();
        file.read_to_end(&mut content)
            .map_err(|e| OdooError::internal(e.to_string()))?;
        Ok(content)
    }

    /// The `_patched_cursor` closure of `registry_test_mode` (common.py:1096):
    /// a test cursor over the given cursor, with the registry test lock.
    pub async fn new_test_cursor(
        cr: &Cursor,
        readonly: bool,
    ) -> OdooResult<Arc<crate::test_cursor::TestCursor>> {
        crate::test_cursor::TestCursor::new(
            cr,
            registry_test_lock(),
            readonly && REGISTRY_READONLY_ENABLED.load(Ordering::SeqCst),
        )
        .await
    }

    /// `BaseCase.registry_test_mode(cr=None, registry=None)` (common.py:1077):
    /// entering registry test mode.
    ///
    /// New cursors returned by the registry will be instances of
    /// `TestCursor` which will wrap the current cursor.
    ///
    /// Defined in BaseCase because used by upgrade for IntegrityCase.
    /// This should be used on TransactionCase only.
    ///
    /// The Python patches `registry.cursor`, `Registry._lock` and
    /// `registry.setup_signaling`; monkeypatching does not exist in the port
    /// (see the status file). The bus `db_connect` patch is not ported
    /// (`odoo.addons.bus` is not ported). The registry to patch comes from
    /// the argument, or the class resources (`cls.registry` / `cls.cr`, see
    /// [`class_registry`] / [`class_cr`]). The with-body is the `body`
    /// argument.
    pub async fn registry_test_mode<T>(
        class: ClassKey,
        cr: Option<Cursor>,
        registry: Option<Arc<Registry>>,
        body: impl for<'a> FnOnce(&'a mut BaseCase) -> BoxFuture<'a, OdooResult<T>> + Send,
    ) -> OdooResult<T> {
        // `assert not cls._registry_patched, 'Can only patch registry once'`
        // — an AssertionError, the failureException.
        if registry_patched() {
            return Err(OdooError::validation("Can only patch registry once"));
        }
        // `if cr is None: cr = cls.cr` / `if registry is None: registry = cls.registry`
        let cr = cr
            .or_else(|| class_cr(class))
            .ok_or_else(|| OdooError::validation("No cursor"))?;
        let registry = registry
            .or_else(|| class_registry(class))
            .ok_or_else(|| OdooError::validation("No registry"))?;
        let _ = (cr, registry, body);
        todo!(
            "TODO(port): tests/common.py:1128-1137 patches registry.cursor / Registry._lock / \
             registry.setup_signaling (monkeypatching does not exist in the port; needs \
             odoo_orm support for a test-cursor mode)"
        );
    }

    /// `BaseCase.assertCanOpenTestCursor` (common.py:1145): asserts that we
    /// can currently open a test cursor. The `odoo.modules.module.current_test`
    /// global is [`crate::common::helpers::current_test`]; the request reads
    /// go through `odoo_http::root::request_opt` (the raw request cookies of
    /// the Python are the parsed Cookie header of the port — see the status
    /// file).
    // (`isinstance(request, Mock)` has no Mock machinery in the port: the
    // branch is dropped, like the `debug_mode` Mock it guarded.)
    pub async fn assertCanOpenTestCursor(&self) -> OdooResult<()> {
        // `if odoo.modules.module.current_test is not self:`
        let current = crate::common::helpers::current_test();
        let is_self = current.as_ref().map(|test| test.id == self.case.id).unwrap_or(false);
        if !is_self {
            let message = format!(
                "Trying to open a test cursor for {} while already in a test {}",
                self.case.canonical_tag(),
                current.as_ref().map(|test| test.canonical_tag.clone()).unwrap_or_default(),
            );
            // `_logger.runbot(message)` — the port logs at INFO.
            log::info!(target: TARGET, "{message}");
            // `raise BadRequest(message)` — werkzeug's BadRequest has no
            // error variant in the port (see the status file).
            return Err(OdooError::internal(message));
        }
        // `if not request or self.http_request_allow_all: return`
        let Some(request) = odoo_http::root::request_opt() else {
            return Ok(());
        };
        if self.http_request_allow_all {
            return Ok(());
        }
        // `http_request_key = request.httprequest.cookies.get(TEST_CURSOR_COOKIE_NAME)`
        let http_request_key = request
            .cookies()
            .get(crate::common::helpers::TEST_CURSOR_COOKIE_NAME)
            .and_then(Value::as_str)
            .map(str::to_string);
        if http_request_key.as_deref() != Some(self.http_request_key.as_str()) {
            let expected = if self.http_request_key.is_empty() {
                "None (request are not enabled)".to_string()
            } else {
                self.http_request_key.clone()
            };
            // `_logger.runbot(...)` — the port logs at INFO (no runbot level
            // in the log facade; same decision as tests-core).
            log::info!(
                target: TARGET,
                "Request with path {} has been ignored during test as it does not contain the \
                 test_cursor cookie or it is expired. (required {expected:?}, got {:?})",
                request.path(),
                http_request_key,
            );
            // `raise BadRequest('Request ignored during test as it does not
            // contain the required cookie.')` — werkzeug's BadRequest has
            // no error variant in the port.
            return Err(OdooError::internal(
                "Request ignored during test as it does not contain the required cookie.",
            ));
        }
        Ok(())
    }

    /// `BaseCase.get_method_additional_tags(test_method)` (common.py:1176):
    /// guess if the test_method is a query_count and adds an
    /// `is_query_count` tag on the test. The Python reads the source of the
    /// method (`inspect.getsource`); Rust functions have no readable source,
    /// so the tagged branch is the seam (see the status file).
    pub fn get_method_additional_tags(&self) -> Vec<String> {
        // `if odoo.tools.config['test_tags'] and 'is_query_count' in
        // odoo.tools.config['test_tags']:`
        let test_tags = odoo::config::config().test_tags.clone();
        let has_tag = !test_tags.is_empty()
            && test_tags
                .split(',')
                .any(|tag| tag.trim() == "is_query_count");
        if has_tag {
            todo!(
                "TODO(port): tests/common.py:1181 uses inspect.getsource to detect \
                 assertQueryCount in the method body (no Rust equivalent)"
            );
        }
        Vec::new()
    }
}

/// `BaseCase.set_registry_readonly_mode(enabled)` (common.py:1139) — the
/// classmethod as a free function over the class attribute.
pub fn set_registry_readonly_mode(enabled: bool) {
    // `assert cls._registry_patched, 'Registry is not patched'` — an
    // AssertionError, the failureException.
    assert!(registry_patched(), "Registry is not patched");
    REGISTRY_READONLY_ENABLED.store(enabled, Ordering::SeqCst);
}

/// One reformatted cell of [`BaseCase::assertRecordValues`]: a plain value,
/// or an [`Approx`] for the float/monetary fields (Python puts the
/// `Approx` objects in the compared dicts; a `Value` cannot hold one).
#[derive(Clone)]
enum Cell {
    Value(Value),
    Approx(Approx),
}

impl Cell {
    fn py_repr(&self) -> String {
        match self {
            Cell::Value(value) => value.py_repr(),
            Cell::Approx(approx) => approx.py_repr(),
        }
    }
}

/// The element comparison of `assertSequenceEqual` on the reformatted rows
/// (Python: the dicts compare through `Approx.__eq__` when an `Approx` is on
/// either side).
async fn cells_eq(expected: &Cell, record: &Cell) -> OdooResult<bool> {
    match (expected, record) {
        (Cell::Value(expected), Cell::Value(record)) => Ok(expected.py_eq(record)),
        (Cell::Value(expected), Cell::Approx(approx)) => {
            Ok(approx.eq_value(expected.to_f64().unwrap_or(f64::NAN)).await)
        }
        // the Python `Approx.__eq__` returns NotImplemented for another
        // `Approx` (an identity comparison); the defensive symmetric forms
        // below are not reachable from `assertRecordValues` (the expected
        // rows never carry `Approx` cells)
        (Cell::Approx(approx), Cell::Value(record)) => {
            Ok(approx.eq_value(record.to_f64().unwrap_or(f64::NAN)).await)
        }
        (Cell::Approx(a), Cell::Approx(b)) => Ok(a.value == b.value),
    }
}

/// The `pprint.pformat` of a reformatted row, for the failure message.
fn rows_repr(rows: &[IndexMap<String, Cell>]) -> String {
    let rows = rows
        .iter()
        .map(|row| {
            let entries = row
                .iter()
                .map(|(key, cell)| format!("'{}': {}", key, cell.py_repr()))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{{{entries}}}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{rows}]")
}

impl std::ops::Deref for BaseCase {
    type Target = crate::case::TestCase;

    fn deref(&self) -> &crate::case::TestCase {
        &self.case
    }
}

impl std::ops::DerefMut for BaseCase {
    fn deref_mut(&mut self) -> &mut crate::case::TestCase {
        &mut self.case
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::helpers::HOST;
    use crate::suite::TestContext;

    fn base_case(method: &'static str) -> BaseCase {
        let registry = Arc::new(Registry::init("test_db", Vec::new()));
        let env = Environment::detached(registry.clone());
        let cr = Cursor::detached("test_db");
        BaseCase::new(
            method,
            Some(("odoo.addons.test_tests.tests.test_common", "SomeCase")),
            registry,
            cr,
            env,
        )
    }

    #[test]
    fn test_default_test_tags() {
        // `__init_subclass__`: default tags under odoo.addons., none outside
        assert_eq!(
            default_test_tags("odoo.addons.sale.tests.test_sale_flow"),
            Some(vec!["standard".to_string(), "post_install".to_string()])
        );
        assert_eq!(default_test_tags("odoo.tests.common"), None);
        // `cls.test_module = cls.__module__.split('.')[2]`
        assert_eq!(test_module_of("odoo.addons.sale.tests.test_sale_flow"), Some("sale"));
        assert_eq!(test_module_of("odoo.tests.common"), None);
        assert_eq!(test_module_of("odoo.addons.base"), Some("base"));
    }

    #[test]
    fn test_class_attributes_defaults() {
        let case = base_case("test_x");
        // longMessage = True, warm = True
        assert!(case.long_message);
        assert!(case.warm);
        // `test_cursor_lock_timeout = 3600 if DISABLE_TIMEOUTS else 20`
        let expected = if *crate::common::helpers::DISABLE_TIMEOUTS { 3600 } else { 20 };
        assert_eq!(test_cursor_lock_timeout(), Duration::from_secs(expected));
        let _ = HOST;
    }

    #[test]
    fn test_dummy_rlock() {
        let lock = DummyRLock;
        lock.acquire();
        {
            let _guard = lock.acquire_guard();
            // reentrant: acquiring again while the guard holds
            lock.acquire();
            lock.release();
        }
        lock.release();
    }

    #[test]
    fn test_accessors_without_db() {
        let case = base_case("test_x");
        assert_eq!(case.uid(), 1, "the detached environment is superuser");
        assert_eq!(case.db_name(), "test_db");
    }

    #[tokio::test]
    async fn test_browse_ref_requires_a_qualified_xid() {
        let case = base_case("test_x");
        // `assert "." in xid, "this method requires ..."`
        let err = case.browse_ref("no_dot_here").await.unwrap_err();
        assert!(err.to_string().contains("fully qualified parameter"));
        // ref_ reports the same through the id path
        let err = case.ref_("still_no_dot").await.unwrap_err();
        assert!(err.to_string().contains("fully qualified parameter"));
    }

    /// `env.ref` needs `ir.model.data`: on a registry without it the ORM
    /// reports the missing model (the lookup reaches the registry).
    #[tokio::test]
    #[should_panic(expected = "\"ir.model.data\" not found in registry")]
    async fn test_browse_ref_needs_ir_model_data() {
        let case = base_case("test_x");
        let _ = case.browse_ref("base.main_company").await;
    }

    /// A case on a null cursor: `assertRaises` opens a savepoint, which needs
    /// an open cursor (`Cursor::null` stands in for the database).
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
            Some(("odoo.addons.test_tests.tests.test_common", "SomeCase")),
            registry,
            cr,
            env,
        )
    }

    #[tokio::test]
    async fn test_assert_raises_wraps_a_savepoint() {
        let mut case = base_case_without_db("test_x");
        // the expected exception is returned, like the `cm.exception`
        let err = case
            .assertRaises(ExpectedException::validation_error(), |_case| {
                Box::pin(async { Err(OdooError::validation("boom")) })
            })
            .await
            .unwrap();
        assert!(matches!(err, OdooError::ValidationError(_)));

        // nothing raised: the assert fails ("... not raised")
        let err = case
            .assertRaises(ExpectedException::user_error(), |_case| Box::pin(async { Ok(()) }))
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "UserError not raised");

        // a wrong exception is re-raised
        let err = case
            .assertRaises(ExpectedException::user_error(), |_case| {
                Box::pin(async { Err(OdooError::validation("boom")) })
            })
            .await
            .unwrap_err();
        assert!(matches!(err, OdooError::ValidationError(_)));
    }

    #[tokio::test]
    async fn test_assert_raises_regex() {
        let mut case = base_case_without_db("test_x");
        let err = case
            .assertRaisesRegex(ExpectedException::validation_error(), "b[oo]+m", |_case| {
                Box::pin(async { Err(OdooError::validation("boom")) })
            })
            .await
            .unwrap();
        assert!(matches!(err, OdooError::ValidationError(_)));
        // the pattern must match
        let err = case
            .assertRaisesRegex(ExpectedException::validation_error(), "no match", |_case| {
                Box::pin(async { Err(OdooError::validation("boom")) })
            })
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "Regex did not match");
    }

    #[test]
    fn test_assert_xml_equal() {
        let case = base_case("test_x");
        // two archs that differ only by blank text are equal
        case.assertXMLEqual(
            "<form><field name=\"a\"/>  <label/></form>",
            "<form>\n  <field name=\"a\"/>\n  <label/>\n</form>",
        )
        .unwrap();
        // a real difference fails
        assert!(case.assertXMLEqual("<form><field name=\"a\"/></form>", "<form/>").is_err());
        // an empty original stays empty (the `if original:` guard)
        case.assertXMLEqual("", "").unwrap();
    }

    #[test]
    fn test_assert_html_equal() {
        let case = base_case("test_x");
        // blank text between the tags is removed by the normalization; the
        // text inside an element is kept (not blank)
        case.assertHTMLEqual("<div>  <span>x</span>  </div>", "<div><span>x</span></div>").unwrap();
        assert!(case.assertHTMLEqual("<div><span>x</span></div>", "<div><span>y</span></div>").is_err());
    }

    #[test]
    fn test_assert_items_equal() {
        let case = base_case("test_x");
        case.assertItemsEqual(&v!([1, 2, 3]), &v!([3, 1, 2]), "").unwrap();
        assert!(case.assertItemsEqual(&v!([1, 2]), &v!([1, 2, 2]), "counts").is_err());
        // the msg is appended to the standard message
        let err = case.assertItemsEqual(&v!([1]), &v!([2]), "extra").unwrap_err();
        assert!(err.to_string().contains("extra"), "got {err}");
    }

    #[test]
    fn test_assert_trees_equal() {
        let case = base_case("test_x");
        let tree1 = odoo_tools::xml_utils::cleanup_xml_node_from_string(
            "<form string=\"X\"><field name=\"a\"/><label/></form>",
            true, false, 0, "  ",
        )
        .unwrap();
        let tree2 = odoo_tools::xml_utils::cleanup_xml_node_from_string(
            "<form string=\"X\"><field name=\"a\"/><label/></form>",
            true, false, 0, "  ",
        )
        .unwrap();
        let root1 = tree1.root_element().unwrap();
        let root2 = tree2.root_element().unwrap();
        case.assertTreesEqual(&root1, &root2, "").unwrap();

        // a different attribute fails
        let tree3 = odoo_tools::xml_utils::cleanup_xml_node_from_string(
            "<form string=\"Y\"><field name=\"a\"/><label/></form>",
            true, false, 0, "  ",
        )
        .unwrap();
        let root3 = tree3.root_element().unwrap();
        assert!(case.assertTreesEqual(&root1, &root3, "attrs").is_err());

        // zip_longest: a missing child fails on assertIsNotNone
        let tree4 = odoo_tools::xml_utils::cleanup_xml_node_from_string(
            "<form string=\"X\"><field name=\"a\"/></form>",
            true, false, 0, "  ",
        )
        .unwrap();
        let root4 = tree4.root_element().unwrap();
        assert!(case.assertTreesEqual(&root1, &root4, "children").is_err());
    }

    /// A registry whose `res.partner` model carries the `name` / `qty`
    /// fields the assertRecordValues tests compare (`env.model` panics for an
    /// unknown model, like Python's KeyError).
    fn partner_records() -> (Arc<Registry>, Records) {
        let mut class = odoo_orm::model_class::ModelClass::new(
            "res.partner",
            odoo_orm::model_class::ModelMeta::new("res.partner"),
        );
        class.fields.insert("name".to_string(), odoo_orm::fields::FieldDef::char("name"));
        class.fields.insert("qty".to_string(), odoo_orm::fields::FieldDef::integer("qty"));
        let mut registry = Registry::init("test_db_partner", Vec::new());
        registry.set_model("res.partner", Arc::new(class));
        let registry = Arc::new(registry);
        let env = Environment::detached(registry.clone());
        (registry, env.model("res.partner"))
    }

    #[tokio::test]
    async fn test_assert_record_values_keys_must_match() {
        let case = base_case("test_x");
        let (_registry, records) = partner_records();

        let mut row1 = Object::new();
        row1.insert("name".to_string(), v!("x"));
        let mut row2 = Object::new();
        row2.insert("other".to_string(), v!("y"));
        let err = case
            .assertRecordValues(&records, &[row1, row2], None)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("must have the same keys"), "got {err}");
    }

    #[tokio::test]
    async fn test_assert_record_values_reports_mismatches() {
        let case = base_case("test_x");
        let (_registry, records) = partner_records();

        let mut row = Object::new();
        row.insert("name".to_string(), v!("x"));
        row.insert("qty".to_string(), v!(2));
        // no records: the size check fails with the rows in the message
        let err = case.assertRecordValues(&records, &[row], None).await.unwrap_err();
        assert!(err.to_string().contains("List sizes differ"), "got {err}");
        assert!(err.to_string().contains("'name': 'x'"), "the rows are reported: {err}");
    }

    #[test]
    fn test_profile_builds_a_profiler() {
        let mut case = base_case("test_profiled");
        let profiler = case.profile("my description", Object::new()).unwrap();
        assert!(profiler.description.as_deref().unwrap_or("").contains("test_profiled"));
        assert!(profiler.description.as_deref().unwrap_or("").contains("warm"));
        assert_eq!(profiler.db.as_deref(), Some("test_db"));
        // the session is reused between calls
        let session = case.profile_session.clone();
        let _ = case.profile("second", Object::new()).unwrap();
        assert_eq!(case.profile_session, session);
    }

    #[test]
    fn test_file_read_reports_missing_files() {
        let err = BaseCase::file_read("some/addon/that/does/not/exist.txt").unwrap_err();
        assert!(!err.to_string().is_empty());
    }

    #[test]
    fn test_forbidden_registry_new() {
        // `Registry` has no Debug, the Result is matched by hand
        match BaseCase::forbidden_registry_new() {
            Ok(_) => panic!("Registry.new must be forbidden during tests"),
            Err(err) => assert_eq!(err.to_string(), "cannot call Registry.new during testing"),
        }
    }

    #[test]
    fn test_class_resources_roundtrip() {
        let class: ClassKey = ("odoo.addons.test_tests.tests.test_common", "WithResources");
        assert!(class_registry(class).is_none());
        let registry = Arc::new(Registry::init("test_db_resources", Vec::new()));
        set_class_registry(class, registry.clone());
        assert!(Arc::ptr_eq(&class_registry(class).unwrap(), &registry));
        set_class_cr(class, Cursor::detached("test_db_resources"));
        assert_eq!(class_cr(class).unwrap().dbname(), "test_db_resources");
        // private keys only: another class sees nothing
        assert!(class_registry(("other", "class")).is_none());
    }

    #[test]
    fn test_registry_patched_flag_and_readonly_mode() {
        // `set_registry_readonly_mode` asserts the registry is patched
        let was_patched = registry_patched();
        let result = std::panic::catch_unwind(|| set_registry_readonly_mode(false));
        assert!(result.is_err(), "Registry is not patched: the assert fires");
        set_registry_patched(true);
        set_registry_readonly_mode(false);
        set_registry_patched(was_patched);
    }
}
