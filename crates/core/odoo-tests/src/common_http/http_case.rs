//! Port of `odoo/tests/common.py` L2622-3073 (unit: tests-http): `HttpCase`,
//! the transactional HTTP TestCase with `url_open` and Chrome headless
//! helpers.
//!
//! Python inherits `HttpCase` from `TransactionCase`; the port composes a
//! [`crate::common::TransactionCase`] and `Deref`s to it (the same shape the
//! other units of the crate build against — see the status file). The
//! per-class `setUpClass` is registered with [`register_http_case_hooks!`],
//! the `HttpCase` counterpart of `register_transaction_case_hooks!`.

use std::sync::Arc;

use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_orm::environments::Environment;
use odoo_orm::method::Ret;
use odoo_orm::registry::Registry;
use odoo_orm::utils::SUPERUSER_ID;

use crate::case::ClassKey;
use crate::common::base_case::{class_cr, class_registry};
use crate::common::helpers::{
    flushing_cursor, get_db_name, CHECK_BROWSER_SLEEP, DISABLE_TIMEOUTS, HOST, TEST_CURSOR_COOKIE_NAME,
};
use crate::common::transaction_case::TransactionCase;
use crate::suite::BoxFuture;

use super::chrome::{BrowserError, ChromeBrowser, ErrorChecker};
use super::mock_client::PreparedRequest;
use super::opener::{JsonRpcException, Opener, OpenerRequest, Response};
use super::url_utils::{parse_qsl, urlencode, urljoin, urlsplit, urlunsplit};

/// The `log` target of the Python module (`_logger`).
const TARGET: &str = "odoo.tests.common";

/// The body of an `HttpCase` with-statement: the counterpart of the
/// `CaseBody` of `base_case.rs`, one level down the composition chain.
pub type HttpCaseBody<T> = for<'a> fn(&'a mut HttpCase) -> BoxFuture<'a, OdooResult<T>>;

/// The `xmlrpclib.ServerProxy` stand-in: the port has no xml-rpc client (see
/// [`super::opener::Transport`]); the proxies keep their url like the Python
/// keeps the `(host, handler)` pair.
#[derive(Clone, Debug)]
pub struct ServerProxy {
    /// the full url of the endpoint (`self.xmlrpc_url + 'common'` and friends).
    pub url: String,
}

impl ServerProxy {
    /// `ServerProxy(url, transport=...)`.
    pub fn new(url: impl Into<String>) -> ServerProxy {
        ServerProxy { url: url.into() }
    }
}

/// `HttpCase` (common.py:2622): transactional HTTP TestCase with `url_open`
/// and Chrome headless helpers.
///
/// The class attributes of the Python become the instance defaults here
/// (`browser_size` `'1366x768'`, `touch_enabled` False, `session` None,
/// `_logger` None): the port carries no class objects, the defaults live on
/// each instance (see the status file).
pub struct HttpCase {
    /// the inherited `TransactionCase` machinery.
    pub txn: TransactionCase,
    /// `HttpCase.browser_size` — read and rewritten (`'x' -> ','`) by the
    /// `ChromeBrowser` constructor.
    pub browser_size: String,
    /// `HttpCase.touch_enabled`.
    pub touch_enabled: bool,
    /// `HttpCase.session`.
    pub session: Option<odoo_http::session::Session>,
    /// `HttpCase._logger` — the logging target (`module.Class.method`), None
    /// until `set_up` ran.
    pub logger_target: Option<String>,
    /// `self.xmlrpc_common` (setUp).
    pub xmlrpc_common: ServerProxy,
    /// `self.xmlrpc_db` (setUp).
    pub xmlrpc_db: ServerProxy,
    /// `self.xmlrpc_object` (setUp, `use_datetime=True`).
    pub xmlrpc_object: ServerProxy,
    /// `self.opener` — the url opener helper (setUp).
    pub opener: Opener,
    /// `self.http_key_sequence` (`itertools.count()`).
    pub http_key_sequence: u64,
}

impl HttpCase {
    /// Wrap a `TransactionCase` as an `HttpCase`.
    pub fn from_txn(txn: TransactionCase) -> HttpCase {
        let cr = txn.base.case.cr.clone();
        HttpCase {
            txn,
            browser_size: "1366x768".to_string(),
            touch_enabled: false,
            session: None,
            logger_target: None,
            xmlrpc_common: ServerProxy::new(""),
            xmlrpc_db: ServerProxy::new(""),
            xmlrpc_object: ServerProxy::new(""),
            opener: Opener::new(cr).expect("an opener for the case"),
            http_key_sequence: 0,
        }
    }

    /// Build the case from the TestCase constructor arguments.
    pub fn new(
        method_name: &'static str,
        class_: Option<ClassKey>,
        registry: Arc<Registry>,
        cr: Cursor,
        env: Environment,
    ) -> HttpCase {
        HttpCase::from_txn(TransactionCase::new(method_name, class_, registry, cr, env))
    }

    /// `HttpCase.setUpClass` (common.py:2632).
    pub async fn set_up_class(class: ClassKey) -> OdooResult<()> {
        // `super().setUpClass()` — TransactionCase's, with its own seams.
        TransactionCase::set_up_class(class).await?;
        // `cls.enterClassContext(cls.registry_test_mode())` — the port's
        // `registry_test_mode` wraps a body, there is nothing to register for
        // the class teardown (see the status file).

        // `ICP = cls.env['ir.config_parameter'];
        //  ICP.set_str('web.base.url', cls.base_url()); ICP.env.flush_all()`
        let registry = class_registry(class)
            .ok_or_else(|| OdooError::internal("the HttpCase class has no registry"))?;
        let cr = class_cr(class)
            .ok_or_else(|| OdooError::internal("the HttpCase class has no cursor"))?;
        let env = Environment::new(cr.clone(), SUPERUSER_ID, Object::new(), false, Arc::clone(&registry))?;
        let mut kwargs = Object::new();
        kwargs.insert("web.base.url".to_string(), Value::from(HttpCase::base_url()));
        env.model("ir.config_parameter")
            .call("set_str", &[Value::from("web.base.url"), Value::from(HttpCase::base_url())], &kwargs)
            .await?;
        env.flush_all().await?;

        // `cls.xmlrpc_url = f'{cls.base_url()}/xmlrpc/2/'` and
        // `cls._logger = logging.getLogger('%s.%s' % (cls.__module__,
        //  cls.__name__))` — the port derives both on the instances (see
        // [`HttpCase::xmlrpc_url`] and [`HttpCase::logger_target`]).
        Ok(())
    }

    /// `HttpCase.base_url` (common.py:2644).
    pub fn base_url() -> String {
        format!("http://{HOST}:{}", HttpCase::http_port())
    }

    /// `HttpCase.http_port` (common.py:2648): `config['http_port']`.
    pub fn http_port() -> i64 {
        odoo::config::config().http_port
    }

    /// `cls.xmlrpc_url` (setUpClass): `f'{cls.base_url()}/xmlrpc/2/'` —
    /// derived here (see `set_up_class`).
    pub fn xmlrpc_url() -> String {
        format!("{}/xmlrpc/2/", HttpCase::base_url())
    }

    /// `cls._logger` (setUpClass) + `self._logger = self._logger.getChild(
    /// self._testMethodName)` (setUp) — the logging target of the instance,
    /// derived from the class key and the method.
    pub fn logger_target(&self) -> Option<String> {
        self.logger_target.clone()
    }

    /// The module.Class target the setUpClass logger would carry
    /// (`'%s.%s' % (cls.__module__, cls.__name__)`).
    fn class_logger_target(&self) -> OdooResult<String> {
        let class = self.txn.base.case.class_.ok_or_else(|| OdooError::internal("the HttpCase has no class"))?;
        Ok(format!("{}.{}", class.0, class.1))
    }

    /// `HttpCase.setUp` (common.py:2651).
    pub async fn set_up(&mut self) -> OdooResult<()> {
        // `super().setUp()`
        self.txn.set_up().await?;

        // `self._logger = self._logger.getChild(self._testMethodName)`
        let target = format!("{}.{}", self.class_logger_target()?, self.txn.base.case.test_method_name);
        self.logger_target = Some(target);

        // the xmlrpc proxies (`transport=Transport(self)`, and
        // `use_datetime=True` for the object one)
        let xmlrpc_url = HttpCase::xmlrpc_url();
        self.xmlrpc_common = ServerProxy::new(format!("{xmlrpc_url}common"));
        self.xmlrpc_db = ServerProxy::new(format!("{xmlrpc_url}db"));
        self.xmlrpc_object = ServerProxy::new(format!("{xmlrpc_url}object"));
        // `self.opener = Opener(self)`
        self.opener = Opener::new(self.txn.base.case.cr.clone())?;
        // `self.http_key_sequence = itertools.count()`
        self.http_key_sequence = 0;

        // the `_patched_run_wkhtmltopdf` patch of setUp (common.py:2665):
        // `report_model = self.env.registry['ir.actions.report'];
        //  old_run_wkhtmltopdf = report_model._run_wkhtmltopdf__;
        //  self.startPatcher(patch.object(report_model, '_run_wkhtmltopdf__',
        //  _patched_run_wkhtmltopdf))` — monkeypatching on the model class
        // does not exist in the port (unit base-ir-actions-report; see the
        // status file). The patched body releases the test lock, disables
        // the flushing cursor and prepends the test-cursor cookie:
        //
        // ```python
        // with release_test_lock(), patch('odoo.tests.common._disable_flushing_cursor', True):
        //     args = ['--cookie', TEST_CURSOR_COOKIE_NAME, http_request_key, *args]
        //     return old_run_wkhtmltopdf(self, args)
        // ```
        //
        // The pieces it needs are `crate::common::helpers::release_test_lock`,
        // `set_disable_flushing_cursor` and `TEST_CURSOR_COOKIE_NAME`.
        Ok(())
    }

    /// `HttpCase.allow_pdf_render` (common.py:2685): HTTPCase does not
    /// require calling allow_pdf_render.
    pub async fn allow_pdf_render<T>(
        &mut self,
        body: impl for<'a> FnOnce(&'a mut HttpCase) -> BoxFuture<'a, OdooResult<T>> + Send,
    ) -> OdooResult<T> {
        log::warn!(target: TARGET, "HTTPCase does not require calling allow_pdf_render");
        body(self).await
    }

    /// `HttpCase.allow_requests` (common.py:2690): allows HTTP requests for
    /// the scope of the body.
    ///
    /// * `browser`: if given, add the cookie to the browser.
    /// * `all_requests`: if True, allows all requests regardless of cookie.
    pub async fn allow_requests<T>(
        &mut self,
        browser: Option<&ChromeBrowser>,
        all_requests: bool,
        body: impl for<'a> FnOnce(&'a mut HttpCase) -> BoxFuture<'a, OdooResult<T>> + Send,
    ) -> OdooResult<T> {
        let body = body;
        let browser = browser;
        // `defer.enter_context(release_test_lock())` — released around the
        // body, re-acquired after it.
        crate::common::helpers::release_test_lock(false, move || {
            async move {
                if all_requests {
                    self.txn.base.http_request_allow_all = true;
                }
                // `new_key = f'{self.canonical_tag}__{next(self.http_key_sequence)}'`
                let sequence = {
                    self.http_key_sequence += 1;
                    self.http_key_sequence
                };
                let new_key = format!("{}__{}", self.canonical_tag(), sequence);
                // `defer.enter_context(patch.object(self, 'http_request_key', new_key))`
                let old_key = std::mem::replace(&mut self.txn.base.http_request_key, new_key.clone());
                // the request threads read the key and the allow-all flag
                // through the current-test snapshot (the Python reads the
                // attributes of the live instance) — keep it in sync, and
                // restore the previous values at the exit.
                let current = crate::common::helpers::current_test().filter(|current| current.id == self.txn.base.case.id);
                let snapshot_state = current.as_ref().map(|current| {
                    let key = std::mem::take(&mut *current.http_request_key.lock().unwrap_or_else(|p| p.into_inner()));
                    let allow_all = current.http_request_allow_all.swap(all_requests, std::sync::atomic::Ordering::SeqCst);
                    *current.http_request_key.lock().unwrap_or_else(|p| p.into_inner()) = new_key.clone();
                    (key, allow_all)
                });
                // the opener cookie is saved and restored at the exit
                // (`defer.callback(self.opener.cookies.set, ...)` /
                // `defer.callback(self.opener.cookies.pop, ...)`)
                let old_cookie = self.opener.cookies_get(TEST_CURSOR_COOKIE_NAME).cloned();
                self.opener.cookies_set(TEST_CURSOR_COOKIE_NAME, &new_key, None, None);
                if let Some(browser) = browser {
                    browser
                        .set_cookie(TEST_CURSOR_COOKIE_NAME, &new_key, "/", HOST)
                        .await?;
                }
                let result = body(self).await;
                // the exit: restore the key and the cookie
                self.txn.base.http_request_key = old_key;
                if let (Some(current), Some((key, allow_all))) = (&current, snapshot_state) {
                    *current.http_request_key.lock().unwrap_or_else(|p| p.into_inner()) = key;
                    current.http_request_allow_all.store(allow_all, std::sync::atomic::Ordering::SeqCst);
                }
                match old_cookie {
                    Some(cookie) => {
                        self.opener.cookies.insert(TEST_CURSOR_COOKIE_NAME.to_string(), cookie);
                    }
                    None => {
                        self.opener.cookies_pop(TEST_CURSOR_COOKIE_NAME);
                    }
                }
                result
            }
        })
        .await
    }

    /// `HttpCase.parse_http_location` (common.py:2716): parse a Location http
    /// header typically found in 201/3xx responses, return the corresponding
    /// parsed url object. The scheme/host are taken from `base_url()` in case
    /// they are missing from the header.
    pub fn parse_http_location(&self, location: &str) -> super::url_utils::SplitResult {
        // `if not location: return urlsplit('')`
        if location.is_empty() {
            return urlsplit("");
        }
        // `s = urlsplit(urljoin(self.base_url(), location))`
        let mut s = urlsplit(&urljoin(&HttpCase::base_url(), location));
        // normalise query parameters
        s.query = urlencode(&parse_qsl(&s.query));
        s
    }

    /// `HttpCase.assertURLEqual` (common.py:2728): assert that two URLs are
    /// equivalent. If any URL is missing a scheme and/or host, assume the
    /// same scheme/host as `base_url()`.
    #[allow(non_snake_case)]
    pub fn assertURLEqual(&self, test_url: &str, truth_url: &str, message: Option<&str>) -> OdooResult<()> {
        let test = self.parse_http_location(test_url);
        let truth = self.parse_http_location(truth_url);
        if test != truth {
            let detail = message
                .map(str::to_string)
                .unwrap_or_else(|| format!("{} != {}", test, truth));
            return Err(self.txn.base.case.fail(format!(
                "{} != {} : {detail}",
                test,
                truth
            )));
        }
        Ok(())
    }

    /// `HttpCase.build_rpc_payload` (common.py:2738): helper to properly
    /// build a jsonrpc payload.
    pub fn build_rpc_payload(params: Option<Value>) -> Object {
        let mut payload = Object::new();
        payload.insert("jsonrpc".to_string(), Value::from("2.0"));
        payload.insert("method".to_string(), Value::from("call"));
        payload.insert("id".to_string(), Value::from(super::encoding::uuid4_str()));
        payload.insert(
            "params".to_string(),
            params.filter(|params| params.is_truthy()).unwrap_or_else(|| v!({})),
        );
        payload
    }

    /// `HttpCase.csrf_token` (common.py:2749): `Request.csrf_token(self)` —
    /// the Python references the undefined name `Request` (`# noqa: F821`),
    /// the method would raise a NameError; the port keeps the signature.
    pub async fn csrf_token(&self) -> OdooResult<String> {
        todo!(
            "TODO(port): tests/common.py:2750 references the undefined name Request \
             (Request.csrf_token(self) — dead code in the Python tree, a NameError)"
        );
    }

    /// `HttpCase.url_open` (common.py:2752).
    #[allow(clippy::too_many_arguments)]
    pub async fn url_open(
        &mut self,
        url: &str,
        data: Option<Value>,
        files: Option<Object>,
        timeout: Option<f64>,
        headers: Option<indexmap::IndexMap<String, String>>,
        json: Option<Value>,
        params: Option<Object>,
        allow_redirects: bool,
        cookies: Option<indexmap::IndexMap<String, String>>,
        method: Option<&str>,
    ) -> OdooResult<Response> {
        // `if DISABLE_TIMEOUTS: timeout = None`
        let timeout = if *DISABLE_TIMEOUTS { None } else { timeout };
        // `if not method and (data or files or json): method = 'POST'`
        let method = method.or_else(|| {
            if data.is_some() || files.is_some() || json.is_some() {
                Some("POST")
            } else {
                None
            }
        });
        // `method = method or 'GET'`
        let method = method.unwrap_or("GET").to_string();
        // `if url.startswith('/'): url = self.base_url() + url`
        let url = if url.starts_with('/') {
            format!("{}{}", HttpCase::base_url(), url)
        } else {
            url.to_string()
        };
        // `return self.opener.request(method, url, params=params, data=data,
        //  json=json, files=files, timeout=timeout, headers=headers,
        //  cookies=cookies, allow_redirects=allow_redirects)`
        self.send_via_opener(OpenerRequest {
            method,
            url,
            params,
            data,
            json,
            files,
            timeout,
            headers,
            cookies,
            allow_redirects,
        })
        .await
    }

    /// The body of `Opener.request` (common.py:2550), as a method of the case
    /// (the Python's opener stores `self.test_case`; the port passes the case
    /// to avoid the reference cycle — see [`super::opener::Opener`]).
    ///
    /// The `assert self.test_case.opener == self` is dropped: the identity
    /// holds by construction (there is one opener per case).
    pub async fn send_via_opener(&mut self, request: OpenerRequest) -> OdooResult<Response> {
        let cr = self.txn.base.case.cr.clone();
        flushing_cursor(&cr, move || {
            async move {
                // `with flushing_cursor(self.cr), self.test_case.allow_requests():`
                self.allow_requests(None, false, move |case| {
                    let request = request;
                    Box::pin(async move {
                        // `res = super().request(*args, **kwargs);
                        //  res.__class__ = Response; return res`
                        let mock = case.opener.real_send(&request).await?;
                        Ok(Response::from_mock(mock))
                    })
                })
                .await
            }
        })
        .await
    }

    /// `HttpCase._wait_remaining_requests` (common.py:2762): wait (and log)
    /// the server threads still processing http requests. The
    /// `threading.enumerate()` of the Python is the thread registry of
    /// `odoo_service::server_threaded`; the `thread.url` attribute the log
    /// reads has no equivalent on the port's `ThreadMeta` (`<UNKNOWN>`).
    pub async fn _wait_remaining_requests(&self, timeout: f64) {
        // `get_http_request_threads()`: the `odoo.service.http.request`
        // threads with `processing_http` set.
        let get_http_request_threads = || {
            odoo_service::server_threaded::enumerate_threads()
                .into_iter()
                .filter(|thread| {
                    thread.name.starts_with("odoo.service.http.request") && thread.processing_http
                })
                .collect::<Vec<_>>()
        };

        let end_time = odoo_tools::profiler::real_time() + timeout;
        let request_threads = get_http_request_threads();
        if request_threads.is_empty() {
            return;
        }
        log::info!(
            target: self.logger_target.as_deref().unwrap_or(TARGET),
            "waiting for threads: {}",
            request_threads.iter().map(|thread| thread.name.as_str()).collect::<Vec<_>>().join(", "),
        );

        while odoo_tools::profiler::real_time() < end_time {
            tokio::time::sleep(std::time::Duration::from_secs_f64(CHECK_BROWSER_SLEEP)).await;
            if get_http_request_threads().is_empty() {
                break;
            }
        }

        let request_threads = get_http_request_threads();
        for thread in &request_threads {
            log::info!(
                target: self.logger_target.as_deref().unwrap_or(TARGET),
                "Stop waiting for thread {} handling request for url {}",
                thread.name, "<UNKNOWN>",
            );
        }

        if !request_threads.is_empty() {
            log::info!(target: self.logger_target.as_deref().unwrap_or(TARGET), "remaining requests");
            odoo_tools::misc::dumpstacks();
        } else {
            log::info!(target: self.logger_target.as_deref().unwrap_or(TARGET), "All HTTP requests finished");
        }
    }

    /// `HttpCase.logout` (common.py:2794).
    pub async fn logout(&mut self, keep_db: bool) -> OdooResult<()> {
        let mut session = self
            .session
            .clone()
            .ok_or_else(|| OdooError::internal("the HttpCase has no session"))?;
        odoo_http::session::logout(&mut session, keep_db).await?;
        odoo_http::session::session_store().save(&session)?;
        self.session = Some(session);
        Ok(())
    }

    /// `HttpCase.update_session` (common.py:2798).
    pub fn update_session(&mut self, items: &Object) -> OdooResult<()> {
        let mut session = self
            .session
            .clone()
            .ok_or_else(|| OdooError::internal("the HttpCase has no session"))?;
        session.update(items);
        odoo_http::session::session_store().save(&session)?;
        self.session = Some(session);
        Ok(())
    }

    /// `HttpCase.update_session_context` (common.py:2802).
    pub fn update_session_context(&mut self, items: &Object) -> OdooResult<()> {
        let mut session = self
            .session
            .clone()
            .ok_or_else(|| OdooError::internal("the HttpCase has no session"))?;
        {
            let context = session.context_mut()?;
            for (key, value) in items {
                context.insert(key.clone(), value.clone());
            }
        }
        odoo_http::session::session_store().save(&session)?;
        self.session = Some(session);
        Ok(())
    }

    /// `HttpCase.authenticate` (common.py:2806).
    pub async fn authenticate(
        &mut self,
        user: Option<&str>,
        password: Option<&str>,
        browser: Option<&ChromeBrowser>,
        session_extra: Option<Object>,
    ) -> OdooResult<odoo_http::session::Session> {
        // `if getattr(self, 'session', None): session_store().delete(self.session)`
        if let Some(previous) = &self.session {
            odoo_http::session::session_store().delete(previous);
        }

        // `self.session = session_store().new()`
        let mut session = odoo_http::session::session_store().new_session();
        // `self.session.update(get_default_session(), db=get_db_name(),
        //  _trace_disable=True)` — saves a query on all requests
        let mut updates = odoo_http::session::get_default_session();
        updates.insert("db".to_string(), Value::from(get_db_name()));
        updates.insert("_trace_disable".to_string(), Value::from(true));
        session.update(&updates);
        {
            let context = session.context_mut()?;
            // `self.session.context['lang'] = DEFAULT_LANG`
            context.insert("lang".to_string(), Value::from(odoo_http::session::DEFAULT_LANG));
            // `self.session.context['host_id'] =
            //  self.env['ir.http']._get_host_id_from_domain(self.base_url())`
            let host_id = ret_value(
                self.txn
                    .base
                    .case
                    .env
                    .model("ir.http")
                    .call("_get_host_id_from_domain", &[Value::from(HttpCase::base_url())], &Object::new())
                    .await?,
                "ir.http._get_host_id_from_domain",
            )?;
            context.insert("host_id".to_string(), host_id);
        }

        let mut session_extra = session_extra.unwrap_or_default();
        if !session_extra.is_empty() {
            // `if extra_ctx := session_extra.pop('context', None):`
            if let Some(extra_ctx) = session_extra.shift_remove("context") {
                if extra_ctx.is_truthy() {
                    if let Some(extra_ctx) = extra_ctx.as_object() {
                        let context = session.context_mut()?;
                        for (key, value) in extra_ctx {
                            context.insert(key.clone(), value.clone());
                        }
                    }
                }
            }
            // `self.session.update(session_extra)`
            let extras = session_extra.clone();
            session.update(&extras);
        }

        // `if user: # if authenticated`
        if user.map(|user| !user.is_empty()).unwrap_or(false) {
            // Flush and clear the current transaction. This is useful, because
            // the call below opens a test cursor, which uses a different cache
            // than this transaction. In the context of a browser, the flush is
            // already done.
            if browser.is_none() {
                let cr = self.txn.base.case.cr.clone();
                flushing_cursor(&cr, || async { Ok(()) }).await?;
            }
            // The `patched_check_credentials` patch of the Python
            // (`patch('odoo.addons.base.models.res_users.ResUsersPatchedInTest
            // ._check_credentials', ...)`) speeds up the check in case the
            // password is hashed with many hashrounds and avoids updating the
            // password — monkeypatching on the model class does not exist in
            // the port (unit base-res-users); the real `_check_credentials`
            // runs (see the status file, Deviations).
            let credential = v!({
                "login": user,
                "password": password,
                "type": "password",
            });
            let env = self
                .txn
                .base
                .case
                .env
                .derived(None, Some(session.context().cloned().unwrap_or_default()), None)?;
            let mut kwargs = Object::new();
            kwargs.insert("interactive".to_string(), Value::from(false));
            let auth_info = ret_value(
                env.model("res.users")
                    .call("authenticate", &[credential], &kwargs)
                    .await?,
                "res.users.authenticate",
            )?;
            // `uid = auth_info['uid']` — False for a failed authentication
            let uid = auth_info
                .get("uid")
                .ok_or_else(|| OdooError::internal("no uid in the auth info"))?
                .to_i64()
                .ok_or_else(|| OdooError::internal("the uid of the auth info is not an integer"))?;
            // `env = api.Environment(self.cr, uid, {})`
            let env = Environment::new(
                self.txn.base.case.cr.clone(),
                uid,
                Object::new(),
                false,
                Arc::clone(&self.txn.base.case.registry),
            )?;
            session.set_uid(uid);
            session.set_login(user);
            session.set_session_token(Value::Null);
            if uid != 0 {
                odoo_http::session::update_session_token(&mut session, &env).await?;
            }
            // `self.session['context'] = dict(env['res.users'].context_get())`
            let context = ret_value(
                env.model("res.users").call("context_get", &[], &Object::new()).await?,
                "res.users.context_get",
            )?;
            let context = context.as_object().cloned().ok_or_else(|| {
                OdooError::internal("res.users.context_get did not return a dict")
            })?;
            {
                let slot = session.context_mut()?;
                *slot = context;
            }
            // `if session_extra and (ctx := session_extra.get('context')):`
            // — dead after the pop of the context above; kept like the Python.
            if !session_extra.is_empty() {
                if let Some(ctx) = session_extra.get("context") {
                    if let Some(ctx) = ctx.as_object() {
                        let slot = session.context_mut()?;
                        for (key, value) in ctx {
                            slot.insert(key.clone(), value.clone());
                        }
                    }
                }
            }
        }

        odoo_http::session::session_store().save(&session)?;
        // Reset the opener: turns out when we set cookies['foo'] we're really
        // setting a cookie on domain='' path='/'. But then our friendly
        // neighborhood server might set a cookie for domain='localhost'
        // path='/' (with the same value) which is considered a *different*
        // cookie following ours rather than the same. When we update our
        // cookie, it's done in-place, so the server-set cookie is still
        // present and (as it follows ours and is more precise) very likely to
        // still be used, therefore our session change is ignored.
        self.opener = Opener::new(self.txn.base.case.cr.clone())?;
        // `self.opener.cookies.set("session_id", self.session.sid, domain=HOST)`
        self.opener.cookies_set("session_id", session.sid(), Some(HOST), None);
        if let Some(browser) = browser {
            log::info!(
                target: self.logger_target.as_deref().unwrap_or(TARGET),
                "Setting session cookie in browser"
            );
            browser.set_cookie("session_id", session.sid(), "/", HOST).await?;
        }

        self.session = Some(session.clone());
        Ok(session)
    }

    /// `HttpCase.fetch_proxy` (common.py:2871): called every time a request
    /// is made from the chrome browser outside the local network; returns a
    /// response that will be sent to the browser to simulate the external
    /// request.
    pub fn fetch_proxy(url: &str) -> Object {
        if url.contains("https://fonts.googleapis.com/css") {
            log::info!(target: TARGET, "External chrome request during tests: Return empty file for {url}");
            // return empty css file, we don't care
            return HttpCase::make_fetch_proxy_response(b"", 200);
        }

        log::info!(target: TARGET, "External chrome request during tests: returning 404 for {url}");
        let mut response = Object::new();
        response.insert("body".to_string(), Value::from(""));
        response.insert("responseCode".to_string(), Value::from(404));
        response.insert("responseHeaders".to_string(), v!([]));
        response
    }

    /// `HttpCase.make_fetch_proxy_response` (common.py:2888).
    pub fn make_fetch_proxy_response(content: &[u8], code: u16) -> Object {
        let mut response = Object::new();
        response.insert("body".to_string(), Value::from(super::encoding::b64encode(content)));
        response.insert("responseCode".to_string(), Value::from(code));
        response.insert(
            "responseHeaders".to_string(),
            v!([
                v!({"name": "access-control-allow-origin", "value": "*"}),
                v!({"name": "cache-control", "value": "public, max-age=10000"}),
            ]),
        );
        response
    }

    /// `HttpCase.browser_js` (common.py:2900): test JavaScript code running
    /// in the browser.
    ///
    /// To signal success test do: `console.log()` with the expected
    /// `success_signal`. Default is "test successful". To signal test failure
    /// raise an exception or call `console.error` with a message. Test will
    /// stop when a failure occurs if `error_checker` is not defined or
    /// returns True for this message.
    #[allow(clippy::too_many_arguments)]
    pub async fn browser_js(
        &mut self,
        url_path: &str,
        code: &str,
        ready: &str,
        login: Option<&str>,
        timeout: f64,
        cookies: Option<&Object>,
        error_checker: Option<ErrorChecker>,
        watch: bool,
        success_signal: &str,
        debug: Option<String>,
        cpu_throttling: Option<i64>,
    ) -> OdooResult<()> {
        let target = self.logger_target.clone().unwrap_or_else(|| TARGET.to_string());
        // `if not self.env.registry.loaded: warning (post_install only)`
        if !self.txn.base.case.registry.loaded {
            log::warn!(target: &target, "HttpCase test should be in post_install only");
        }
        // the coverage timeout bump (`inspect.stack()` looking for
        // coverage/execfile.py) is dropped: no frame introspection.

        // increase timeout if in debug mode or with the timeouts disabled
        let mut timeout = timeout;
        let mut watch = watch;
        if debug.is_some() {
            watch = true;
            timeout = 1e6;
        } else if *DISABLE_TIMEOUTS {
            timeout = 1e6;
        }
        if watch {
            log::warn!(target: &target, "watch mode is only suitable for local testing");
        }

        // `browser = ChromeBrowser(self, headless=not watch, ...)`
        let browser = ChromeBrowser::new(self, success_signal, !watch, debug.clone()).await?;

        // `with self.allow_requests(browser=browser), contextlib.ExitStack() as atexit:`
        // the body runs on a clone of the browser (the closure of the body is
        // generic over the receiver lifetime; it cannot hold a borrow of the
        // local browser).
        let browser_ref = browser.clone();
        let url_path = url_path.to_string();
        let code = code.to_string();
        let ready = ready.to_string();
        let login = login.map(str::to_string);
        let cookies = cookies.cloned();
        self.allow_requests(Some(&browser), false, move |case| {
            Box::pin(async move {
                let browser_ref = &browser_ref;
                let debug_ref = debug.as_ref();
                // `atexit.enter_context(flushing_cursor(self.cr))` — the
                // flushing-cursor exit runs last (see the LIFO order below).
                let cr = case.txn.base.case.cr.clone();
                flushing_cursor(&cr, move || {
                    async move {
                        // `atexit.callback(self._wait_remaining_requests)`
                        // and `atexit.enter_context(browser.cleanup)` run
                        // before the flushing-cursor exit (LIFO).
                        let outcome: OdooResult<()> = async {
                            // `if "bus.bus" in self.env.registry:` — the
                            // websocket kick and the `_post_dispatch` patch
                            // need the bus addon and monkeypatching.
                            if case.txn.base.case.registry.contains("bus.bus") {
                                todo!(
                                    "TODO(port): tests/common.py:2946 patches IrHttp._post_dispatch \
                                     and WebsocketConnectionHandler.websocket_allowed (odoo.addons.bus \
                                     is not ported, and monkeypatching does not exist)"
                                );
                            }

                            // `self.authenticate(login, login, browser=browser)`
                            case.authenticate(login.as_deref(), login.as_deref(), Some(browser_ref), None)
                                .await?;
                            // `url = urljoin(self.base_url(), url_path)`
                            let mut url = urljoin(&HttpCase::base_url(), &url_path);
                            if watch {
                                // `qs['watch'] = '1'; qs['debug'] = 'assets'`
                                let mut parsed = urlsplit(&url);
                                let mut qs = parse_qsl(&parsed.query);
                                qs.push(("watch".to_string(), "1".to_string()));
                                if debug_ref.is_some() {
                                    qs.push(("debug".to_string(), "assets".to_string()));
                                }
                                parsed.query = urlencode(&qs);
                                url = urlunsplit(&parsed);
                            }
                            log::info!(target: &target, "Open \"{url}\" in browser");

                            // `browser.screencaster.start()`
                            {
                                let screencaster =
                                    browser_ref.screencaster.lock().unwrap_or_else(|p| p.into_inner());
                                if let Some(screencaster) = screencaster.as_ref() {
                                    screencaster.start(browser_ref);
                                }
                            }
                            // `if cookies: browser.set_cookie(...)`
                            if let Some(cookies) = &cookies {
                                for (name, value) in cookies {
                                    browser_ref.set_cookie(name, &value.to_string(), "/", HOST).await?;
                                }
                            }

                            // `cpu_throttling_os = os.environ.get(
                            //  'ODOO_BROWSER_CPU_THROTTLING')`
                            let cpu_throttling_os = std::env::var("ODOO_BROWSER_CPU_THROTTLING").ok();
                            let cpu_throttling = cpu_throttling_os
                                .as_deref()
                                .and_then(|rate| rate.parse::<i64>().ok())
                                .or(cpu_throttling);
                            if let Some(rate) = cpu_throttling {
                                let level = if cpu_throttling_os.is_some() {
                                    log::Level::Info
                                } else {
                                    log::Level::Warn
                                };
                                log::log!(
                                    target: &target,
                                    level,
                                    "CPU throttling mode is only suitable for local testing - \
                                     Throttling browser CPU to {rate}x slowdown and extending \
                                     timeout to {timeout} sec"
                                );
                                browser_ref.throttle(Some(rate)).await?;
                            }

                            // `browser.navigate_to(url, wait_stop=not bool(ready))`
                            browser_ref.navigate_to(&url, ready.is_empty()).await?;

                            // Needed because tests like test01.js (qunit
                            // tests) are passing a ready code = ""
                            let ready_code = if ready.is_empty() { None } else { Some(ready.as_str()) };
                            let ready_ok = browser_ref._wait_ready(ready_code, timeout).await?;
                            case.assertTrue(
                                ready_ok,
                                &format!("The ready \"{ready}\" code was always falsy"),
                            )?;

                            // `try: browser._wait_code_ok(...) except
                            //  ChromeBrowserException as e: error = e`
                            let error = match browser_ref._wait_code_ok(&code, timeout, error_checker).await {
                                Ok(()) => None,
                                Err(BrowserError::Browser(exception)) => Some(exception),
                                Err(other) => return Err(OdooError::internal(other.to_string())),
                            };
                            // dont keep initial traceback, keep that outside of except
                            if let Some(error) = error {
                                return Err(case.fail(error.to_string()));
                            }
                            Ok(())
                        }
                        .await;

                        // the atexit unwinding (LIFO): the browser cleanups,
                        // then the wait for the remaining requests
                        if let Err(error) = browser_ref.stop().await {
                            log::warn!(target: &target, "error during the browser cleanup: {error}");
                        }
                        case._wait_remaining_requests(10.0).await;
                        outcome
                    }
                })
                .await
            })
        })
        .await
    }

    /// `HttpCase.start_tour` (common.py:3004): wrapper for `browser_js` to
    /// start the given `tour_name` with the optional delay between steps
    /// `step_delay`. Other arguments from `browser_js` can be passed.
    pub async fn start_tour(
        &mut self,
        url_path: &str,
        tour_name: &str,
        step_delay: Option<f64>,
        code: Option<String>,
        ready: Option<String>,
        timeout: Option<f64>,
        debug: Option<String>,
    ) -> OdooResult<()> {
        let target = self.logger_target.clone().unwrap_or_else(|| TARGET.to_string());
        let options = v!({
            "stepDelay": step_delay.unwrap_or(0.0),
            "debug": debug.clone().map(Value::from).unwrap_or(Value::from(false)),
        });
        // `code = kwargs.pop('code', f"odoo.startTour({tour_name!r}, {json.dumps(options)})")`
        let code = code.unwrap_or_else(|| {
            // `{tour_name!r}` — the Python repr single-quotes the name
            format!("odoo.startTour('{tour_name}', {})", odoo_http::requestlib::json_dumps(&options))
        });
        // `ready = kwargs.pop('ready', f"odoo.isTourReady({tour_name!r})")`
        let ready = ready.unwrap_or_else(|| format!("odoo.isTourReady('{tour_name}')"));
        let timeout = timeout.unwrap_or(60.0);

        if step_delay.is_some() {
            log::warn!(target: &target, "step_delay is only suitable for local testing");
        }
        let _ = (url_path, &code, &ready, timeout, &target);
        // The `Users` patches of the Python (`patch.object(Users,
        // 'tour_enabled', False)`, `patch.object(Users,
        // '_post_model_setup__', _post_model_setup__)`,
        // `patch.object(Users, '_compute_tour_enabled', lambda _: None)`) —
        // monkeypatching on the model class does not exist in the port (unit
        // base-res-users). The patched `_post_model_setup__` sets
        // `Users.tour_enabled = False` after the model setup.
        todo!(
            "TODO(port): tests/common.py:3024 patches res.users tour_enabled / \
             _post_model_setup__ / _compute_tour_enabled (monkeypatching on the model \
             class, unit base-res-users); after the patches the call is \
             self.browser_js(url_path, code, ready, timeout=timeout, \
             success_signal=\"tour succeeded\", **kwargs)"
        );
    }

    /// `HttpCase.profile` (common.py:3029): for http_case, also patch
    /// `_get_profiler_context_manager` in order to profile all requests.
    pub fn profile(
        &mut self,
        description: &str,
        kwargs: Object,
    ) -> OdooResult<odoo_tools::profiler::Profiler> {
        // `sup = super(); _profiler = sup.profile(**kwargs)`
        let profiler = self.txn.base.profile(description, kwargs)?;
        let _ = &profiler;
        // `profiler.Nested(_profiler, patch(
        //  'odoo.http.router._get_profiler_context_manager', route_profiler))`
        todo!(
            "TODO(port): tests/common.py:3039 patches odoo.http.router._get_profiler_context_manager \
             (unit http-routing, not in the unit shim)"
        );
        // The `route_profiler` wrapper, for the integrator:
        //
        // ```python
        // def route_profiler(request):
        //     _route_profiler = sup.profile(description=request.httprequest.full_path,
        //                                   db=_profiler.db)
        //     _profiler.sub_profilers.append(_route_profiler)
        //     return _route_profiler
        // ```
    }

    /// `HttpCase.get_method_additional_tags` (common.py:3041): guess if the
    /// test_method is a tour and add an `is_tour` tag on the test.
    pub fn get_method_additional_tags(&self) -> Vec<String> {
        // `additional_tags = super().get_method_additional_tags(test_method)`
        let additional_tags = self.txn.base.get_method_additional_tags();
        // `if odoo.tools.config['test_tags'] and 'is_tour' in
        //  odoo.tools.config['test_tags']:`
        let test_tags = odoo::config::config().test_tags.clone();
        let has_tag =
            !test_tags.is_empty() && test_tags.split(',').any(|tag| tag.trim() == "is_tour");
        if has_tag {
            // `method_source = inspect.getsource(test_method); if
            //  'self.start_tour' in method_source: additional_tags.append('is_tour')`
            todo!(
                "TODO(port): tests/common.py:3047 uses inspect.getsource(test_method) to \
                 detect self.start_tour (Rust functions have no readable source)"
            );
        }
        additional_tags
    }

    /// `HttpCase.make_jsonrpc_request` (common.py:3052): make a JSON-RPC
    /// request to the server.
    ///
    /// Raises requests.HTTPError if one occurred (the `raise_for_status` of
    /// the response), and `JsonRpcException` if the response contains an
    /// error.
    pub async fn make_jsonrpc_request(
        &mut self,
        route: &str,
        params: Option<Value>,
        headers: Option<indexmap::IndexMap<String, String>>,
        cookies: Option<indexmap::IndexMap<String, String>>,
        timeout: f64,
    ) -> OdooResult<Value> {
        // `if DISABLE_TIMEOUTS: timeout = None`
        let timeout = if *DISABLE_TIMEOUTS { None } else { Some(timeout) };
        let payload = v!({
            "id": 0,
            "jsonrpc": "2.0",
            "method": "call",
            "params": params.clone().filter(|params| params.is_truthy()).unwrap_or_else(|| v!({})),
        });
        // `response = self.opener.post(urljoin(self.base_url(), route),
        //  json={...}, headers=..., cookies=..., timeout=...)`
        let mut request = OpenerRequest {
            method: "POST".to_string(),
            url: urljoin(&HttpCase::base_url(), route),
            json: Some(payload),
            headers,
            cookies,
            timeout,
            ..Default::default()
        };
        request.allow_redirects = true;
        let response = self.send_via_opener(request).await?;
        // `response.raise_for_status()`
        response.raise_for_status()?;
        // `decoded_response = response.json()`
        let decoded = response.json()?;
        // `if 'error' in decoded_response: raise JsonRpcException(...)`
        if decoded.contains_key("error") {
            let error = decoded.get("error").cloned().unwrap_or_else(|| null);
            let code = error
                .get("code")
                .and_then(Value::to_i64)
                .ok_or_else(|| OdooError::internal("no code in the jsonrpc error"))?;
            let message = error
                .get("data")
                .and_then(|data| data.get("name"))
                .map(Value::to_string)
                .ok_or_else(|| OdooError::internal("no data.name in the jsonrpc error"))?;
            return Err(JsonRpcException::new(code, message).into());
        }
        // `return decoded_response['result']`
        Ok(decoded.get("result").cloned().unwrap_or_else(|| null))
    }

    /// The `PreparedRequest` of an `OpenerRequest` (the `requests` prepare
    /// step, exposed for the tests).
    pub fn prepare(request: &OpenerRequest, opener: &Opener) -> OdooResult<PreparedRequest> {
        let mut headers = opener.headers.clone();
        if let Some(request_headers) = &request.headers {
            for (name, value) in request_headers {
                headers.insert(name.clone(), value.clone());
            }
        }
        Ok(PreparedRequest::new(
            request.method.to_uppercase(),
            request.url.clone(),
            headers,
            Vec::new(),
        ))
    }
}

impl std::ops::Deref for HttpCase {
    type Target = TransactionCase;

    fn deref(&self) -> &TransactionCase {
        &self.txn
    }
}

impl std::ops::DerefMut for HttpCase {
    fn deref_mut(&mut self) -> &mut TransactionCase {
        &mut self.txn
    }
}

/// The downgrade of a `Ret` to a `Value` (the `records` shape serializes as
/// the list of ids, like the RPC layer does).
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(records) => {
            let _ = what;
            Ok(Value::from(records.int_ids()?))
        }
    }
}

/// Register the `setUpClass`/`tearDownClass` of an `HttpCase` class in the
/// [`crate::case::ClassHooks`] registry — the `HttpCase` counterpart of
/// `register_transaction_case_hooks!` (a `ClassHooks` field is a `fn` pointer
/// and cannot capture the class key, so the macro inlines it).
///
/// ```ignore
/// register_http_case_hooks!(("odoo.addons.my_addon.tests.test_x", "MyHttpCase"));
/// ```
#[macro_export]
macro_rules! register_http_case_hooks {
    ($class:expr) => {{
        // an HttpCase IS a TransactionCase: the registration marks the class
        // for the `isinstance(current_test, TransactionCase)` check of
        // `flushing_cursor`
        $crate::common::transaction_case::mark_transaction_case_class($class);
        $crate::case::register_class_hooks(
            $class,
            $crate::case::ClassHooks {
                setUpClass: || {
                    Box::pin(async move {
                        $crate::common_http::http_case::HttpCase::set_up_class($class).await
                    })
                },
                tearDownClass: || Box::pin(async move { Ok(()) }),
            },
        );
    }};
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common_http::chrome::remote_debugging_port;
    use crate::common_http::chrome::ChromeBrowser;
    use crate::common_http::mock_client::{JsonCtor, MockHTTPClient, StatusCtor};

    /// An HttpCase on a scratch registry and a detached cursor (the same
    /// fixture the decorators unit of tests-common uses).
    fn http_case(method: &'static str) -> HttpCase {
        let registry = Arc::new(Registry::init("test_db", Vec::new()));
        let env = Environment::detached(registry.clone());
        let cr = Cursor::detached("test_db");
        HttpCase::new(
            method,
            Some(("odoo.addons.test_tests.tests.test_http", "HttpThing")),
            registry,
            cr,
            env,
        )
    }

    #[test]
    fn test_defaults_and_urls() {
        let case = http_case("test_defaults");
        // the class attributes of the Python
        assert_eq!(case.browser_size, "1366x768");
        assert!(!case.touch_enabled);
        assert!(case.session.is_none());
        assert!(case.logger_target.is_none());
        assert_eq!(remote_debugging_port(), 0);
        // base_url/http_port/xmlrpc_url
        let url = HttpCase::base_url();
        assert!(url.starts_with("http://127.0.0.1:"), "{url}");
        assert_eq!(
            HttpCase::xmlrpc_url(),
            format!("{}/xmlrpc/2/", HttpCase::base_url())
        );
    }

    #[test]
    fn test_parse_http_location() {
        let case = http_case("test_parse_location");
        // an empty location: the empty split
        let empty = case.parse_http_location("");
        assert_eq!(empty, super::super::url_utils::SplitResult::default());

        // a relative path is resolved against the base_url
        let location = case.parse_http_location("/web/login");
        assert_eq!(location.scheme, "http");
        assert_eq!(location.netloc, format!("127.0.0.1:{}", HttpCase::http_port()));
        assert_eq!(location.path, "/web/login");

        // the query parameters are normalized (blank values dropped by
        // parse_qsl, the encoding is quote_plus)
        let location = case.parse_http_location("/web?a=1&b=&c=x%20y");
        assert_eq!(location.path, "/web");
        assert_eq!(location.query, "a=1&c=x+y");

        // an absolute url is kept as-is
        let location = case.parse_http_location("https://example.com:443/p?k=1");
        assert_eq!(location.scheme, "https");
        assert_eq!(location.netloc, "example.com:443");
        assert_eq!(location.path, "/p");
    }

    #[test]
    fn test_assert_url_equal() {
        let case = http_case("test_assert_url");
        // the scheme/host defaults are assumed
        let base = HttpCase::base_url();
        case.assertURLEqual("/web/login", &format!("{base}/web/login"), None).unwrap();
        // the queries compare normalized
        case.assertURLEqual("/p?a=1&b=", &format!("{base}/p?a=1"), None).unwrap();
        // a difference fails, with the custom or the default message
        let error = case
            .assertURLEqual("/web/login", "/web/signup", Some("wrong location"))
            .unwrap_err();
        assert!(error.to_string().contains("wrong location"), "{error}");
        let error = case.assertURLEqual("/a", "/b", None).unwrap_err();
        assert!(error.to_string().contains("/a") && error.to_string().contains("/b"));
    }

    #[test]
    fn test_build_rpc_payload() {
        let payload = HttpCase::build_rpc_payload(Some(v!({"service": "common"})));
        assert_eq!(payload.str("jsonrpc").unwrap(), "2.0");
        assert_eq!(payload.str("method").unwrap(), "call");
        let id = payload.str("id").unwrap();
        let shape = regex::Regex::new(
            r"^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$",
        )
        .unwrap();
        assert!(shape.is_match(id), "{id}");
        assert_eq!(payload.object("params").unwrap().str("service").unwrap(), "common");
        // `params or {}` — a falsy params becomes the empty dict
        let payload = HttpCase::build_rpc_payload(None);
        assert!(payload.object("params").unwrap().is_empty());
        let payload = HttpCase::build_rpc_payload(Some(v!({})));
        assert!(payload.object("params").unwrap().is_empty());
    }

    #[test]
    fn test_fetch_proxy_and_make_fetch_proxy_response() {
        // the fonts css requests get an empty file
        let response = HttpCase::fetch_proxy("https://fonts.googleapis.com/css?family=x");
        assert_eq!(response.int("responseCode").unwrap(), 200);
        assert_eq!(response.str("body").unwrap(), "");
        let headers = response.array("responseHeaders").unwrap();
        assert_eq!(headers.len(), 2);
        assert_eq!(headers[0].as_object().unwrap().str("name").unwrap(), "access-control-allow-origin");
        // any other external request gets the 404 dict
        let response = HttpCase::fetch_proxy("https://www.google.com/analytics.js");
        assert_eq!(response.int("responseCode").unwrap(), 404);
        assert_eq!(response.str("body").unwrap(), "");
        assert!(response.array("responseHeaders").unwrap().is_empty());
        // the custom response: base64 body, the code, the two headers
        let response = HttpCase::make_fetch_proxy_response(b"odoo", 200);
        assert_eq!(response.str("body").unwrap(), "b2Rvbw==");
        assert_eq!(response.int("responseCode").unwrap(), 200);
    }

    #[tokio::test]
    async fn test_allow_requests_patches_key_and_cookie() {
        let mut case = http_case("test_allow_requests");
        assert!(case.txn.base.http_request_key.is_empty());
        case.allow_requests(None, false, allow_requests_body).await.unwrap();
        // one call, one key `canonical_tag__1`
        let keys = ALLOWED_KEYS.lock().unwrap().clone();
        assert_eq!(keys.len(), 1);
        let key = &keys[0];
        assert!(key.starts_with(&case.canonical_tag()) && key.ends_with("__1"), "{key}");
        // after the body: the key is restored and the cookie popped
        assert!(case.txn.base.http_request_key.is_empty());
        assert!(case.opener.cookies_get(TEST_CURSOR_COOKIE_NAME).is_none());
    }

    /// The keys observed inside `allow_requests` bodies (a static because a
    /// body is an `fn` pointer and cannot capture).
    static ALLOWED_KEYS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

    fn allow_requests_body(case: &mut HttpCase) -> BoxFuture<'_, OdooResult<()>> {
        Box::pin(async move {
            // inside the body: the key is patched, the cookie is set
            let key = case.txn.base.http_request_key.clone();
            ALLOWED_KEYS.lock().unwrap().push(key.clone());
            assert_eq!(
                case.opener
                    .cookies_get(TEST_CURSOR_COOKIE_NAME)
                    .map(|c| c.value.as_str()),
                Some(key.as_str())
            );
            Ok(())
        })
    }

    #[tokio::test]
    async fn test_url_open_reaches_the_flushing_cursor_gate() {
        // the opener path starts with flushing_cursor, whose
        // `isinstance(current_test, TransactionCase)` gate reports the
        // missing current test (the simulate-commit branch behind it needs
        // the odoo-orm transaction internals)
        let mut case = http_case("test_url_open");
        let error: OdooError = case
            .url_open("/web/login", None, None, Some(12.0), None, None, None, true, None, None)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("only available for TransactionCase"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn test_make_jsonrpc_request_reaches_the_flushing_cursor_gate() {
        // the mock client intercepts the request before the wire, so the
        // JSON-RPC error unwrapping can be exercised once the simulate-commit
        // region of flushing_cursor lands; today its isinstance gate reports
        // the missing current test
        let mock = Arc::new(
            MockHTTPClient::new(
                Some(&HttpCase::base_url()),
                None,
                None,
                StatusCtor::Constant(200),
                Some(JsonCtor::Constant(v!({
                    "jsonrpc": "2.0",
                    "id": 0,
                    "error": v!({
                        "code": 200,
                        "message": "Odoo Server Error",
                        "data": v!({"name": "odoo.exceptions.MissingError"}),
                    }),
                }))),
                None,
                None,
                None,
            )
            .unwrap(),
        );
        let _guard = mock.enter();
        let mut case = http_case("test_jsonrpc");
        let error: OdooError = case
            .make_jsonrpc_request("/jsonrpc", Some(v!({"service": "db"})), None, None, 12.0)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("only available for TransactionCase"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn test_update_session_without_a_session_errors() {
        let mut case = http_case("test_update_session");
        let items = v!({"login": "admin"}).as_object().cloned().unwrap();
        let error = case.update_session(&items).unwrap_err();
        assert!(error.to_string().contains("has no session"), "{error}");
        let error = case.update_session_context(&items).unwrap_err();
        assert!(error.to_string().contains("has no session"), "{error}");
        let error = case.logout(true).await.unwrap_err();
        assert!(error.to_string().contains("has no session"), "{error}");
    }

    #[tokio::test]
    async fn test_update_session_round_trip_through_the_store() {
        let mut case = http_case("test_update_session_ctx");
        // a session as authenticate would create one (through the store)
        let mut session = odoo_http::session::session_store().new_session();
        session.update(&odoo_http::session::get_default_session());
        case.session = Some(session);
        // update_session_context writes through to the store
        let items = v!({"active_test": false}).as_object().cloned().unwrap();
        case.update_session_context(&items).unwrap();
        let stored = case.session.clone().unwrap();
        let context = stored.context().unwrap();
        assert_eq!(context.get("active_test"), Some(&Value::from(false)));
        // the session file exists under the store directory
        assert!(odoo_http::session::session_store().get(stored.sid(), true).contains("context"));
        odoo_http::session::session_store().delete(&stored);
    }

    #[tokio::test]
    async fn test_handle_console_via_browser_for_test() {
        // the browser-side flow HttpCase drives (no chrome launched): the
        // console success signal settles the browser result (no websocket:
        // the _check_form task finds no dirty form)
        let browser = ChromeBrowser::for_test("test_http_case_browser", "tour succeeded", None);
        let console = v!({
            "type": "log",
            "args": vec![v!({"type": "string", "value": "tour succeeded"})],
        });
        browser.handle_console(&console).unwrap();
        match browser.result().result(Some(1.0)).await {
            Ok(value) => assert_eq!(value, Value::from(true)),
            other => panic!("expected success, got {other:?}"),
        }
    }

    #[test]
    fn test_get_method_additional_tags_without_config() {
        let case = http_case("test_additional_tags");
        // without the is_tour tag in config.test_tags, nothing is added (the
        // source-inspection branch is the seam)
        let tags = case.get_method_additional_tags();
        assert!(tags.is_empty());
    }

    #[test]
    fn test_prepare_reuses_the_session_headers() {
        let case = http_case("test_prepare");
        let mut opener = Opener::new(case.txn.base.case.cr.clone()).unwrap();
        opener
            .headers
            .insert("Accept".to_string(), "application/json".to_string());
        let request = OpenerRequest {
            method: "get".to_string(),
            url: format!("{}/web/login", HttpCase::base_url()),
            ..Default::default()
        };
        let prepared = HttpCase::prepare(&request, &opener).unwrap();
        assert_eq!(prepared.method, "GET");
        assert_eq!(prepared.headers.get("Accept").map(String::as_str), Some("application/json"));
    }
}
