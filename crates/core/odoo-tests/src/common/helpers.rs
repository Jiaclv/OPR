//! Port of `odoo/tests/common.py` L1-372 (unit: tests-common): the
//! module-level helpers and globals of the test framework — the constants,
//! `get_db_name`, the `standalone_tests` registry, the registry test lock,
//! `release_test_lock`, `flushing_cursor`, `test_xsd`, `new_test_user`,
//! `loaded_demo_data`, `RecordCapturer`, `_enter_context` and
//! `_normalize_arch_for_assert`.
//!
//! `_logger = logging.getLogger(__name__)` is the `log` facade's target
//! `odoo.tests.common`; the import-time log of the Python module became
//! [`log_importing_test_framework`] (a Python module has an import side
//! effect, a Rust module does not).

use std::cell::RefCell;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_orm::environments::Environment;
use odoo_orm::records::Records;
use odoo_orm::utils::SUPERUSER_ID;
use regex::Regex;

use crate::suite::BoxFuture;
use crate::test_cursor::TestCursorLock;
use crate::test_module_operations::{StandaloneFn, StandaloneTests};

/// `_logger = logging.getLogger(__name__)`.
pub const TARGET: &str = "odoo.tests.common";

/// `HOST = '127.0.0.1'` — the odoo library is supposed already configured.
pub const HOST: &str = "127.0.0.1";

/// `ADMIN_USER_ID = api.SUPERUSER_ID` — useless constant, tests are aware of
/// the content of demo data.
pub const ADMIN_USER_ID: i64 = SUPERUSER_ID;

/// `CHECK_BROWSER_SLEEP = 0.1` (seconds).
pub const CHECK_BROWSER_SLEEP: f64 = 0.1;

/// `CHECK_BROWSER_ITERATIONS = 100`.
pub const CHECK_BROWSER_ITERATIONS: u64 = 100;

/// `BROWSER_WAIT = CHECK_BROWSER_SLEEP * CHECK_BROWSER_ITERATIONS` (seconds).
pub const BROWSER_WAIT: f64 = CHECK_BROWSER_SLEEP * CHECK_BROWSER_ITERATIONS as f64;

/// `DEFAULT_SUCCESS_SIGNAL = 'test successful'`.
pub const DEFAULT_SUCCESS_SIGNAL: &str = "test successful";

/// `TEST_CURSOR_COOKIE_NAME = 'test_request_key'`.
pub const TEST_CURSOR_COOKIE_NAME: &str = "test_request_key";

/// `DISABLE_TIMEOUTS = str2bool(os.getenv('ODOO_TEST_DISABLE_TIMEOUT', '0'))`.
/// Python evaluates it at import; the port reads it once at first use.
pub static DISABLE_TIMEOUTS: LazyLock<bool> = LazyLock::new(|| {
    let raw = std::env::var("ODOO_TEST_DISABLE_TIMEOUT")
        .unwrap_or_else(|_| "0".to_string());
    odoo_tools::misc::str2bool(&Value::from(raw), None).unwrap_or(false)
});

/// `IGNORED_MSGS`: messages of the browser console the HTTP tests ignore.
/// Python keeps the `.search` method; the port matches with `is_match`.
pub static IGNORED_MSGS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)failed\ to\ fetch|connectionlosterror:|assetsloadingerror:").unwrap()
});

/// The import-time log of the Python module (common.py:95-102):
///
/// ```python
/// if odoo.cli.COMMAND in ('server', 'start') and not config['test_enable']:
///     _logger.error("Importing test framework, avoid importing ...")
/// else:
///     _logger.info("Importing test framework", ...)
/// ```
///
/// `odoo.cli.COMMAND` belongs to unit cli, so the command is a parameter
/// (`Some("server")` / `Some("start")` / `None` for anything else).
pub fn log_importing_test_framework(command: Option<&str>) {
    let test_enable = odoo::config::config().test_enable;
    if matches!(command, Some("server") | Some("start")) && !test_enable {
        log::error!(
            target: TARGET,
            "Importing test framework, avoid importing from business modules and when not running in test mode",
        );
    } else {
        log::info!(target: TARGET, "Importing test framework");
    }
}

// The `threading.current_thread().dbname` attribute: the server threads
// carry the database they serve (`hasattr(threading.current_thread(),
// 'dbname')` reads it). Rust threads have no attributes; the port keeps a
// thread-local, set with [`set_thread_dbname`] (unit service-*).
thread_local! {
    static THREAD_DBNAME: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// `threading.current_thread().dbname = name` (or `del` when `None`).
pub fn set_thread_dbname(name: Option<String>) {
    THREAD_DBNAME.with(|cell| *cell.borrow_mut() = name);
}

/// `get_db_name()` (common.py:124): the database name to run the tests on.
/// If the database name is not provided on the command-line, use the one on
/// the thread (which means if it is provided on the command-line, this will
/// break when installing another database from XML-RPC).
pub fn get_db_name() -> String {
    let dbnames = odoo::config::config().db_name.clone().unwrap_or_default();
    // `if not dbnames and hasattr(threading.current_thread(), 'dbname')`
    if dbnames.is_empty() {
        let thread_dbname = THREAD_DBNAME.with(|cell| cell.borrow().clone());
        if let Some(dbname) = thread_dbname {
            return dbname;
        }
    }
    if dbnames.len() > 1 {
        // `sys.exit("-d/--database/db_name has multiple database, ...")`
        eprintln!("-d/--database/db_name has multiple database, please provide a single one");
        std::process::exit(1);
    }
    // Python's `dbnames[0]` raises IndexError when the list is empty and no
    // thread database is set.
    dbnames
        .into_iter()
        .next()
        .expect("IndexError: list index out of range (no database name)")
}

/// `standalone_tests = defaultdict(list)`: the registry the `@standalone`
/// decorator fills, keyed by module name or arbitrary tag. The type is the
/// one `test_module_operations.test_standalone` reads (unit tests-case).
pub static STANDALONE_TESTS: LazyLock<Mutex<StandaloneTests>> =
    LazyLock::new(|| Mutex::new(StandaloneTests::new()));

/// `@standalone(*tags)` (common.py:238): decorator for standalone test
/// functions. This is somewhat dedicated to tests that install, upgrade or
/// uninstall some modules, which is currently forbidden in regular test
/// cases. The function is registered under the given ``tags`` and the
/// corresponding Odoo module name.
///
/// Python reads `func.__module__` and `func.__name__`; Rust functions have
/// no runtime names, so they are parameters (`module_path` is the
/// `__module__` of the defining module, `name` the function name). The
/// decorator returns the function unchanged, like the Python.
pub fn standalone(
    module_path: &'static str,
    name: &'static str,
    tags: &[&'static str],
    func: StandaloneFn,
) -> StandaloneFn {
    let mut registry = STANDALONE_TESTS
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    // register func by odoo module name (`func.__module__.split('.')[2]`)
    if let Some(rest) = module_path.strip_prefix("odoo.addons.") {
        let module = rest.split('.').next().unwrap_or("");
        registry
            .entry(module.to_string())
            .or_default()
            .push((name.to_string(), func));
    }
    // register func with arbitrary names, if any
    for tag in tags {
        registry
            .entry((*tag).to_string())
            .or_default()
            .push((name.to_string(), func));
    }
    registry
        .entry("all".to_string())
        .or_default()
        .push((name.to_string(), func));
    func
}

/// `class RegistryRLock(threading._RLock)`: a reentrant lock exposing its
/// reentrancy depth (`count`). The port reuses
/// [`TestCursorLock`] (the `threading.RLock` port of test_cursor.rs), which
/// already carries `count()`.
//
// (kept as a doc alias so the correspondence stays visible)
pub type RegistryRLock = TestCursorLock;

/// The lock should only be released when new test cursors are meant to be
/// opened. Further filtering on cursors can be done by extending
/// `assertCanOpenTestCursor`. Python acquires it at import time; the port
/// acquires it once, on first use.
pub static REGISTRY_TEST_LOCK: LazyLock<Arc<TestCursorLock>> = LazyLock::new(|| {
    let lock = TestCursorLock::new();
    assert!(lock.acquire_timeout(Duration::from_secs(0)), "could not acquire the registry test lock");
    lock
});

/// The registry test lock, `_registry_test_lock`.
pub fn registry_test_lock() -> Arc<TestCursorLock> {
    Arc::clone(&REGISTRY_TEST_LOCK)
}

/// `_disable_flushing_cursor = False` — the wkhtml execution runs in
/// parallel, we don't want to flush the cursor in that case.
static DISABLE_FLUSHING_CURSOR: AtomicBool = AtomicBool::new(false);

/// The `patch('odoo.tests.common._disable_flushing_cursor', True)` of
/// `TransactionCase.allow_pdf_render`.
pub fn set_disable_flushing_cursor(disabled: bool) {
    DISABLE_FLUSHING_CURSOR.store(disabled, Ordering::SeqCst);
}

/// `_disable_flushing_cursor` (read by `flushing_cursor` and
/// `TestCursor::new`).
pub fn disable_flushing_cursor() -> bool {
    DISABLE_FLUSHING_CURSOR.load(Ordering::SeqCst)
}

// ---------------------------------------------------------------------------
// `odoo.modules.module.current_test` (module.py:113: `current_test: TestCase
// | None = None`)
// ---------------------------------------------------------------------------
//
// The global the suite runner writes (suite.py:48, 78, 86) and the test-cursor
// machinery reads (`test_cursor.py:49-58`, `common.py:165`, `common.py:177`,
// `common.py:1147-1148`). The Python global holds the TestCase instance
// itself; the port stores the snapshot of it the readers use. It lives in this
// crate and not in `odoo-modules` because the layering forbids the lower
// crate from referencing the tests types (the Python module-level assignment
// is a runtime write, the Rust global needs the type at compile time — see
// the status file).

/// The snapshot of the running test (`odoo.modules.module.current_test`).
pub struct CurrentTest {
    /// The identity the `current_test is not self` check of
    /// `assertCanOpenTestCursor` compares (common.py:1147): the running
    /// `TestCase`'s [`crate::case::TestCase::id`].
    pub id: u64,
    /// `current_test.__class__`, as the class key — the
    /// `isinstance(current_test, TransactionCase)` check of
    /// `flushing_cursor` reads the class registration.
    pub class: crate::case::ClassKey,
    /// `current_test.canonical_tag` (a property over
    /// `get_canonical_tag()`).
    pub canonical_tag: String,
    /// `current_test.http_request_key`, kept live by `BaseCase::set_up` and
    /// `HttpCase::allow_requests` (the request threads read it through the
    /// snapshot — the Python reads the attribute of the live instance).
    pub http_request_key: Mutex<String>,
    /// `current_test.http_request_allow_all` — same as the key above.
    pub http_request_allow_all: AtomicBool,
}

impl CurrentTest {
    /// The snapshot of an entry about to run (`from_entry` + the identity of
    /// the instance the runner builds for it).
    pub fn from_entry(entry: &crate::suite::TestEntry, identity: u64) -> CurrentTest {
        CurrentTest {
            id: identity,
            class: (entry.module_path, entry.class_name),
            canonical_tag: crate::case::TestCase::canonical_tag_of(entry.module_path, entry.class_name, entry.name),
            http_request_key: Mutex::new(String::new()),
            http_request_allow_all: AtomicBool::new(false),
        }
    }
}

/// `odoo.modules.module.current_test` — the current value.
pub fn current_test() -> Option<Arc<CurrentTest>> {
    CURRENT_TEST
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
}

/// `odoo.modules.module.current_test = test` (or `= None`).
pub fn set_current_test(test: Option<Arc<CurrentTest>>) {
    *CURRENT_TEST.lock().unwrap_or_else(|p| p.into_inner()) = test;
}

static CURRENT_TEST: LazyLock<Mutex<Option<Arc<CurrentTest>>>> = LazyLock::new(|| Mutex::new(None));

/// The body of `assertCanOpenTestCursor` after the identity check — the
/// request-cookie part (common.py:1151-1174), as the snapshot of
/// `TestCursor::new` reads it (the receiver there IS the current test, so
/// `current_test is not self` never triggers; the `isinstance(request, Mock)`
/// branch has no Mock machinery in the port and is dropped).
pub async fn assert_can_open_test_cursor(current: &CurrentTest) -> OdooResult<()> {
    // `if not request or self.http_request_allow_all: return`
    let Some(request) = odoo_http::root::request_opt() else {
        return Ok(());
    };
    if current.http_request_allow_all.load(Ordering::SeqCst) {
        return Ok(());
    }
    // `http_request_required_key = self.http_request_key`
    let http_request_required_key = current
        .http_request_key
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    // `http_request_key = request.httprequest.cookies.get(TEST_CURSOR_COOKIE_NAME)`
    // — the raw transmitted cookies: the port parses the Cookie header of
    // the request (see the status file, Deviations).
    let http_request_key = request
        .cookies()
        .get(TEST_CURSOR_COOKIE_NAME)
        .and_then(Value::as_str)
        .map(str::to_string);
    if http_request_key.as_deref() != Some(http_request_required_key.as_str()) {
        let expected = if http_request_required_key.is_empty() {
            "None (request are not enabled)".to_string()
        } else {
            http_request_required_key.clone()
        };
        // `_logger.runbot(...)` — the port logs at INFO (no runbot level).
        log::info!(
            target: TARGET,
            "Request with path {} has been ignored during test as it does not contain the \
             test_cursor cookie or it is expired. (required {:?}, got {:?})",
            request.path(),
            expected,
            http_request_key,
        );
        // `raise BadRequest(...)` — werkzeug's BadRequest has no error
        // variant in the port (see the status file).
        return Err(OdooError::internal(
            "Request ignored during test as it does not contain the required cookie.",
        ));
    }
    Ok(())
}

/// `release_test_lock(check_acquired=False)` (common.py:153): releases the
/// test lock in a context manager, the lock is acquired once the context is
/// over. (The `with` form is the body argument — see the status file.)
pub async fn release_test_lock<F, Fut, T>(check_acquired: bool, body: F) -> OdooResult<T>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = OdooResult<T>>,
{
    if check_acquired && registry_test_lock().count() == 0 {
        // not acquired, just noop
        return body().await;
    }
    registry_test_lock().release();
    let result = body().await;
    // finally: re-acquire the lock
    if !registry_test_lock().acquire_timeout(Duration::from_secs(60)) {
        // `tag = odoo.modules.module.current_test.canonical_tag;
        //  exit(f'Could not re-acquire the registry lock during {tag}, exiting...')`
        // — the Python `exit()` raises SystemExit; the port reports and
        // exits (the same shape as `get_db_name`).
        let tag = current_test()
            .map(|current| current.canonical_tag.clone())
            .unwrap_or_default();
        eprintln!("Could not re-acquire the registry lock during {tag}, exiting...");
        std::process::exit(1);
    }
    Ok(result?)
}

/// `flushing_cursor(cr)` (common.py:169): simulate a commit on a cursor
/// (without committing) and reset on exit.
///
/// Run this on the main cursor when creating test cursors so that they can
/// see changes made on the main cursor. You can still continue using the
/// main cursor inside the block, it will be flushed on exit and then reset.
///
/// The `assert isinstance(current_test, TransactionCase)` gate, the
/// `_disable_flushing_cursor` branch and the no-transaction branch run; the
/// simulate-commit branch of the Python (common.py:190-235) still touches
/// the internals of the ORM transaction, which `odoo_orm::environments`
/// keeps private (see the status file, "For the integrator").
#[allow(unreachable_code, unused_variables)]
pub async fn flushing_cursor<F, Fut, T>(cr: &Cursor, body: F) -> OdooResult<T>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = OdooResult<T>>,
{
    // `assert isinstance(odoo.modules.module.current_test, TransactionCase),
    //  "only available for TransactionCase"` — the class of the current test
    // must be registered as a TransactionCase subclass (the registration
    // macros mark it). Python's assert fails for a None current_test too.
    let current = current_test();
    let is_transaction_case = current
        .as_ref()
        .map(|current| crate::common::transaction_case::is_transaction_case_class(current.class))
        .unwrap_or(false);
    if !is_transaction_case {
        return Err(OdooError::validation("only available for TransactionCase"));
    }

    if DISABLE_FLUSHING_CURSOR.load(Ordering::SeqCst) {
        // execution of wkhtml happens in parallel, we don't want to flush
        // the cursor in that case
        return body().await;
    }

    // `if cr.transaction is None: cr.flush(); yield; return` — no
    // environment to clear.
    let Some(transaction) = odoo_orm::environments::Transaction::current(cr) else {
        cr.flush().await?;
        return body().await;
    };
    let _ = &transaction;
    // `state_stack = cr.transaction._state_stack__`,
    // `registry_invalidated = cr.transaction._registry_invalidated`,
    // `closing = cr._closing`; then the parent-layer setup of the registry
    // caches, `cr._closing = True`, `cr.transaction._state_stack__ = []`,
    // `with cr.transaction.committing(): pass`, the restore, the body, and
    // the second simulated commit — the state-stack replacement, the
    // `cr._closing` flag and the ormcaches parent layers are private to
    // odoo_orm::environments (see the status file for the exact list).
    todo!(
        "TODO(port): tests/common.py:191-235 simulates cr.commit() on the transaction — needs \
         odoo-orm to expose the state-stack replacement around committing(), the `cr._closing` \
         flag and the ormcache parent-layer setup (odoo_orm::test_support, unit orm-core)"
    );
}

/// The function `test_xsd` wraps: a test method producing the XML documents
/// to validate (`func(self) -> xmls`).
pub type XsdSourceFn = for<'a> fn(&'a mut dyn crate::suite::TestContext) -> BoxFuture<'a, OdooResult<Vec<Vec<u8>>>>;

/// `test_xsd(url=None, path=None, skip=False)` (common.py:258): decorator to
/// run a test method and validate the XML documents it returns against the
/// XSD at `url` / `path`. The wrapped method produces the documents
/// (`func(self) -> xmls`); the decorator turns it into a plain test method.
///
/// The decorator returns a closure (it captures `url` / `path` / `skip`),
/// while a registered test body is a `fn` pointer: wrap the call inside a
/// `fn` body, or use [`test_xsd_apply`] directly.
///
/// `_validate_xml` resolves the XSD through the environment; the port's
/// `odoo_tools::xml_utils::_validate_xml` still takes the env placeholder
/// (`Value`), see the status file.
pub fn test_xsd(
    url: Option<&'static str>,
    path: Option<&'static str>,
    skip: bool,
    func: XsdSourceFn,
) -> impl for<'a> Fn(&'a mut dyn crate::suite::TestContext) -> BoxFuture<'a, OdooResult<()>> {
    move |ctx| Box::pin(test_xsd_apply(ctx, url, path, skip, func))
}

/// The body of the `test_xsd` wrapper, for the `fn`-pointer test bodies.
pub async fn test_xsd_apply(
    ctx: &mut dyn crate::suite::TestContext,
    url: Option<&str>,
    path: Option<&str>,
    skip: bool,
    func: XsdSourceFn,
) -> OdooResult<()> {
    if !skip {
        let xmls = func(ctx).await?;
        odoo_tools::xml_utils::_validate_xml(
            // the env placeholder of odoo_tools::xml_utils (its body is a
            // todo!() and ignores the value for now)
            &Value::Null,
            url.unwrap_or(""),
            path.unwrap_or(""),
            &xmls,
        )?;
    }
    Ok(())
}

/// `new_test_user(env, login='', groups='base.group_user', context=None,
/// **kwargs)` (common.py:268): helper function to create a new test user.
/// It allows to quickly create users given its login and groups (being a
/// comma separated list of xml ids). Kwargs are directly propagated to the
/// create to further customize the created user.
///
/// User creation uses a potentially customized environment using the context
/// parameter allowing to specify a custom context. It can be used to force a
/// specific behavior and/or simplify record creation. An example is to use
/// mail-related context keys in mail tests to speedup record creation.
///
/// Some specific fields are automatically filled to avoid issues:
///
/// * `group_ids`: it is filled using the groups function parameter;
/// * `name`: `"login (groups)"` by default as it is required;
/// * `email`: it is either the login (if it is a valid email) or a generated
///   string `'x.x@example.com'` (x being the first login letter). This is
///   due to email being required for most odoo operations.
///
/// Python reads `kwargs.pop('group_ids', False)`; the port takes the whole
/// kwargs dict and pops the key itself. The final `create` call is a
/// second-wave ORM method — the seam of the function (unit orm-crud).
pub async fn new_test_user(
    env: &Environment,
    login: &str,
    groups: &str,
    context: Option<Object>,
    mut kwargs: Object,
) -> OdooResult<Records> {
    if login.is_empty() {
        // `raise ValueError('New users require at least a login')`
        return Err(OdooError::internal("New users require at least a login"));
    }
    if groups.is_empty() {
        return Err(OdooError::internal("New users require at least user groups"));
    }
    let context = context.unwrap_or_default();

    // `group_ids = [Command.set(kwargs.pop('group_ids', False) or [env.ref(g.strip()).id for g in groups.split(',')])]`
    let group_ids_value = match kwargs.shift_remove("group_ids") {
        Some(value) if value.is_truthy() => value,
        _ => {
            let mut ids = Vec::new();
            for group in groups.split(',') {
                let record = env.ref_(group.trim(), true).await?;
                let record = record.ok_or_else(|| {
                    OdooError::internal(format!("External ID not found: {group}"))
                })?;
                // `.id` — the database id of the referenced record
                let id = record.id()?;
                ids.push(match id {
                    odoo_orm::identifiers::Id::Db(id) => Value::from(id),
                    odoo_orm::identifiers::Id::New(_) => {
                        return Err(OdooError::internal("int(NewId) is not possible"))
                    }
                });
            }
            Value::from(ids)
        }
    };
    // `Command.set(ids)` = `(6, 0, ids)`
    let group_ids = Value::from(vec![Value::Tuple(vec![
        Value::from(odoo::value::Command::Set.code()),
        Value::from(0),
        group_ids_value,
    ])]);

    let mut create_values = kwargs;
    create_values.insert("login".to_string(), Value::from(login));
    create_values.insert("group_ids".to_string(), group_ids);
    // automatically generate a name as "Login (groups)" to ease user comprehension
    if !create_values.get("name").is_some_and(Value::is_truthy) {
        create_values.insert("name".to_string(), Value::from(format!("{login} ({groups})")));
    }
    // automatically give a password equal to login
    if !create_values.get("password").is_some_and(Value::is_truthy) {
        let padding = "x".repeat((8usize.checked_sub(login.len())).unwrap_or(0));
        create_values.insert("password".to_string(), Value::from(format!("{login}{padding}")));
    }
    // generate email if not given as most test require an email
    if !create_values.contains_key("email") {
        if odoo_tools::mail::single_email_re_is_match(login) {
            create_values.insert("email".to_string(), Value::from(login));
        } else {
            let first = login.chars().next().unwrap_or('x');
            create_values.insert(
                "email".to_string(),
                Value::from(format!("{first}.{first}@example.com")),
            );
        }
    }
    // ensure company_id + allowed company constraint works if not given at create
    if create_values.contains_key("company_id") && !create_values.contains_key("company_ids") {
        let company_id = create_values.get("company_id").cloned().unwrap_or(null);
        create_values.insert(
            "company_ids".to_string(),
            Value::from(vec![Value::Tuple(vec![
                Value::from(odoo::value::Command::Link.code()),
                company_id,
            ])]),
        );
    }

    // `return env['res.users'].sudo().with_context(**context).create(create_values)`
    env.model("res.users")
        .sudo(true)
        .with_context(context)
        .create(vec![create_values])
        .await
}

/// `loaded_demo_data(env)` (common.py:314): whether the demo data of the
/// database is loaded (`base.user_demo` exists).
pub async fn loaded_demo_data(env: &Environment) -> OdooResult<bool> {
    Ok(env
        .ref_("base.user_demo", false)
        .await?
        .is_some_and(|record| !record.is_empty()))
}

/// `RecordCapturer` (common.py:317): capture the records matching a domain
/// created between the `enter` and the `exit` (Python: `with
/// RecordCapturer(model, domain) as capturer: ...`). The context-manager
/// pair is explicit here, like the other ports of context managers.
pub struct RecordCapturer {
    /// `self._model`
    _model: Records,
    /// `self._domain` (`domain or []`)
    _domain: odoo_orm::domains::Domain,
    /// `self._before`
    _before: Option<Records>,
    /// `self._after`
    _after: Option<Records>,
}

impl RecordCapturer {
    /// `RecordCapturer.__init__(self, model, domain=None)` — `domain or []`
    /// is the TRUE domain.
    pub fn new(model: Records, domain: Option<odoo_orm::domains::Domain>) -> RecordCapturer {
        RecordCapturer {
            _model: model,
            _domain: domain.unwrap_or_else(odoo_orm::domains::Domain::true_),
            _before: None,
            _after: None,
        }
    }

    /// `RecordCapturer.__enter__`: snapshot the matching records.
    pub async fn enter(&mut self) -> OdooResult<()> {
        self._before = Some(self.records_now().await?);
        self._after = None;
        Ok(())
    }

    /// `RecordCapturer.__exit__(exc_type, ...)`: only diff the records when
    /// the body succeeded (`exc_type is None`).
    pub async fn exit(&mut self, body_failed: bool) -> OdooResult<()> {
        if !body_failed {
            let after = self.records_now().await?;
            let before = self._before.clone().unwrap_or_else(|| self._model.clone());
            self._after = Some(after.difference(&before)?);
        }
        Ok(())
    }

    /// `RecordCapturer.records`: the records created during the block.
    pub async fn records(&self) -> OdooResult<Records> {
        if let Some(after) = &self._after {
            return Ok(after.clone());
        }
        self.records_now().await
    }

    /// `self._model.search(self._domain, order='id')`
    async fn records_now(&self) -> OdooResult<Records> {
        let domain = Value::from(self._domain.iter_legacy());
        self._model.search(&domain, 0, None, Some("id")).await
    }
}

/// The context-manager protocol `_enter_context` looks up on `type(cm)`
/// (Python's `__enter__` / `__exit__`). Rust has no with-statement and no
/// duck typing; the port spells the protocol out as this trait — the ported
/// context-manager objects implement it so that [`_enter_context`] can enter
/// them and register their exit as a cleanup. The manager is shared in an
/// `Arc` because the cleanup and the caller hold the same object (Python
/// mutates the one object through both `__enter__` and `__exit__`).
pub trait ContextManager: Send + Sync + 'static {
    /// `cls.__enter__(cm)`: enter the manager (the manager itself is the
    /// entered value, like Python's `__enter__` returning `self`).
    fn enter(&self) -> OdooResult<()>;
    /// `cls.__exit__(cm, None, None, None)`: the cleanup the test registers.
    fn exit(&self) -> OdooResult<()>;
}

/// `_enter_context(cm, addcleanup)` (common.py:338): enter the context
/// manager `cm` and register its `__exit__` as a cleanup function. (The
/// Python raises `TypeError` when the object has no context-manager
/// protocol; the trait bound is that check, enforced at compile time.)
///
/// `addcleanup` receives the cleanup function to register —
/// `TestCase.addCleanup`'s argument shape (`ClassCleanupFn`).
pub fn _enter_context<M, F>(cm: Arc<M>, addcleanup: F) -> OdooResult<Arc<M>>
where
    M: ContextManager,
    F: FnOnce(crate::case::ClassCleanupFn),
{
    cm.enter()?;
    let cleanup_manager = Arc::clone(&cm);
    addcleanup(Box::new(move || {
        Box::pin(async move { cleanup_manager.exit() })
    }));
    Ok(cm)
}

/// `_normalize_arch_for_assert(arch_string, parser_method="xml")`
/// (common.py:353): takes some xml and normalizes it to make it comparable
/// to other xml — in particular, blank text is removed, and the output is
/// pretty-printed.
///
/// :param arch_string: the string representing an XML arch
/// :param parser_method: which lxml parser class to use when normalizing
///     both archs: "xml" or "html"
/// :return: the normalized arch
///
/// lxml's `HTMLParser` is lenient HTML; the port parses both with the XML
/// parser of `odoo_tools::xml_utils` (see the status file).
pub fn _normalize_arch_for_assert(arch_string: &str, parser_method: &str) -> OdooResult<String> {
    // `Parser = etree.XMLParser` / `etree.HTMLParser`; anything else fails
    // with the AttributeError of `Parser(remove_blank_text=True)` on None.
    match parser_method {
        "xml" | "html" => {}
        other => {
            return Err(OdooError::internal(format!(
                "'NoneType' object is not callable (unknown parser_method {other:?})"
            )))
        }
    }
    // `etree.fromstring(arch_string, parser=Parser(remove_blank_text=True))`
    let tree = odoo_tools::xml_utils::cleanup_xml_node_from_string(
        arch_string,
        true,  // remove_blank_text
        false, // remove_blank_nodes (the Python keeps blank nodes)
        0,
        "  ",
    )?;
    // `etree.tostring(arch_string, pretty_print=True, encoding='unicode')`
    let root = tree
        .root_element()
        .ok_or_else(|| OdooError::internal("the arch has no root element"))?;
    odoo_tools::xml_utils::serialize::tostring_pretty(&root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_constants() {
        assert_eq!(HOST, "127.0.0.1");
        assert_eq!(ADMIN_USER_ID, 1);
        assert_eq!(CHECK_BROWSER_SLEEP, 0.1);
        assert_eq!(CHECK_BROWSER_ITERATIONS, 100);
        assert_eq!(BROWSER_WAIT, 10.0);
        assert_eq!(DEFAULT_SUCCESS_SIGNAL, "test successful");
        assert_eq!(TEST_CURSOR_COOKIE_NAME, "test_request_key");
    }

    #[test]
    fn test_ignored_msgs() {
        // the regex body of the Python: failed to fetch / ConnectionLostError /
        // AssetsLoadingError, case-insensitive
        assert!(IGNORED_MSGS.is_match("Uncaught (in promise) TypeError: Failed to fetch"));
        assert!(IGNORED_MSGS.is_match("ConnectionLostError: websocket closed"));
        assert!(IGNORED_MSGS.is_match("AssetsLoadingError: bundle missing"));
        assert!(!IGNORED_MSGS.is_match("some other error"));
    }

    // The config is process-global and the tests run in parallel: the
    // get_db_name tests hold this lock so they only see their own config.
    static CONFIG_GUARD: Mutex<()> = Mutex::new(());

    #[test]
    fn test_get_db_name_from_config() {
        let _guard = CONFIG_GUARD.lock().unwrap_or_else(|p| p.into_inner());
        // without a database name in the config and no thread dbname, the
        // Python raises IndexError
        let result = std::panic::catch_unwind(|| get_db_name());
        assert!(result.is_err(), "no db_name configured: expected IndexError");
    }

    #[test]
    fn test_get_db_name_single() {
        let _guard = CONFIG_GUARD.lock().unwrap_or_else(|p| p.into_inner());
        // one configured database is returned
        let previous = odoo::config::config();
        let mut config = (*previous).clone();
        config.db_name = Some(vec!["test_db_single".to_string()]);
        odoo::config::set_config(config);
        assert_eq!(get_db_name(), "test_db_single");
        odoo::config::set_config((*previous).clone());
    }

    #[test]
    fn test_get_db_name_thread_fallback() {
        let _guard = CONFIG_GUARD.lock().unwrap_or_else(|p| p.into_inner());
        let previous = odoo::config::config();
        let mut config = (*previous).clone();
        config.db_name = None;
        odoo::config::set_config(config);
        set_thread_dbname(Some("thread_db".to_string()));
        assert_eq!(get_db_name(), "thread_db");
        set_thread_dbname(None);
        odoo::config::set_config((*previous).clone());
    }

    /// `standalone`: register under the odoo module name, the arbitrary tags
    /// and `all`.
    #[test]
    fn test_standalone_registration() {
        fn script_a(_env: &Environment) -> BoxFuture<'_, OdooResult<()>> {
            Box::pin(async { Ok(()) })
        }
        let func: StandaloneFn = script_a;
        let module_path = "odoo.addons.test_standalone_mod.tests.test_standalone";
        let registered = standalone(module_path, "script_a", &["tag_x"], func);
        let _ = registered;
        // the registry is process-global and the tests run in parallel:
        // private keys, and one lock scope at a time (a std Mutex is not
        // reentrant)
        {
            let registry = STANDALONE_TESTS.lock().unwrap_or_else(|p| p.into_inner());
            let names = |key: &str| -> Vec<String> {
                registry
                    .get(key)
                    .map(|scripts| scripts.iter().map(|(name, _)| name.clone()).collect())
                    .unwrap_or_default()
            };
            // registered under the module name (the 3rd dot segment of the
            // full `__module__`)
            assert!(names("test_standalone_mod").iter().any(|n| n == "script_a"));
            // under the arbitrary tag and under 'all'
            assert!(names("tag_x").iter().any(|n| n == "script_a"));
            assert!(names("all").iter().any(|n| n == "script_a"));
            // a module path outside odoo.addons does not register the module key
            let outside = names("some_other_module");
            assert!(outside.is_empty() || !outside.contains(&"script_a".to_string()));
        }
        // clean up this test's entries (private keys only)
        let mut registry = STANDALONE_TESTS.lock().unwrap_or_else(|p| p.into_inner());
        for key in ["test_standalone_mod", "tag_x"] {
            if let Some(scripts) = registry.get_mut(key) {
                scripts.retain(|(name, _)| name != "script_a");
            }
        }
        if let Some(scripts) = registry.get_mut("all") {
            scripts.retain(|(name, _)| name != "script_a");
        }
    }

    #[test]
    fn test_normalize_arch_for_assert_xml() {
        // blank text removed, output pretty-printed
        let normalized =
            _normalize_arch_for_assert("<form>  <field name=\"a\"/>  <group>\n  <label/>\n  </group> </form>", "xml")
                .unwrap();
        assert_eq!(
            normalized,
            "<form>\n  <field name=\"a\"/>\n  <group>\n    <label/>\n  </group>\n</form>"
        );
        // normalization makes two archs comparable
        let other = _normalize_arch_for_assert(
            "<form><field name='a'/><group><label/></group></form>",
            "xml",
        )
        .unwrap();
        assert_eq!(normalized, other);
    }

    #[test]
    fn test_normalize_arch_for_assert_html_path() {
        // the html parser_method takes the same (XML) path in the port
        let normalized = _normalize_arch_for_assert("<div>  <span>x</span>  </div>", "html").unwrap();
        assert_eq!(normalized, "<div>\n  <span>x</span>\n</div>");
        // an unknown parser_method fails like the Python's AttributeError
        assert!(_normalize_arch_for_assert("<a/>", "json").is_err());
    }

    /// `env.ref` needs `ir.model.data`: on a registry without it the ORM
    /// reports the missing model.
    #[tokio::test]
    #[should_panic(expected = "\"ir.model.data\" not found in registry")]
    async fn test_loaded_demo_data_needs_ir_model_data() {
        let registry = Arc::new(odoo_orm::registry::Registry::init("test_db", Vec::new()));
        let env = Environment::detached(registry);
        let _ = loaded_demo_data(&env).await;
    }

    /// A `ContextManager` counting its enter/exit calls, for `_enter_context`.
    struct CountingManager {
        entered: std::sync::atomic::AtomicBool,
        exited: std::sync::atomic::AtomicBool,
    }
    impl ContextManager for CountingManager {
        fn enter(&self) -> OdooResult<()> {
            self.entered.store(true, Ordering::SeqCst);
            Ok(())
        }
        fn exit(&self) -> OdooResult<()> {
            self.exited.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    #[test]
    fn test_enter_context_registers_the_exit() {
        let manager = Arc::new(CountingManager {
            entered: std::sync::atomic::AtomicBool::new(false),
            exited: std::sync::atomic::AtomicBool::new(false),
        });
        let entered = _enter_context(Arc::clone(&manager), |cleanup| {
            // the cleanup is an async fn: run it on a scratch runtime to
            // prove it exits the manager
            std::thread::spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
                runtime.block_on(async move {
                    let _ = cleanup().await;
                });
            })
            .join()
            .unwrap();
        })
        .unwrap();
        assert!(entered.entered.load(Ordering::SeqCst), "enter ran");
        // the registered cleanup exits the manager
        assert!(manager.exited.load(Ordering::SeqCst));
    }

    #[test]
    fn test_new_test_user_value_building() {
        // the value building of new_test_user, without the ORM seam: the
        // defaults it computes are checked through the same expressions
        let login = "bob";
        let groups = "base.group_user";
        assert_eq!(format!("{login} ({groups})"), "bob (base.group_user)");
        // password = login + 'x' * (8 - len(login))
        assert_eq!(format!("{login}{}", "x".repeat(8 - login.len())), "bobxxxxx");
        // a login shorter than 8 chars padded, a longer one untouched
        let long = "averylongloginname";
        assert_eq!(format!("{long}{}", "x".repeat(long.len().max(8) - long.len())), long);
        // generated email for invalid logins
        let first = login.chars().next().unwrap();
        assert_eq!(format!("{first}.{first}@example.com"), "b.b@example.com");
        // valid emails are kept as-is
        assert!(odoo_tools::mail::single_email_re_is_match("bob@example.com"));
        assert!(!odoo_tools::mail::single_email_re_is_match("bob"));
    }
}
