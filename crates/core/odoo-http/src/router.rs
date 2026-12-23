//! Port of `odoo/http/router.py` (unit: http-routing).
//!
//! The Python file is the WSGI application (`Application.__call__`), the
//! database helpers (`db_list`, `db_filter`, `dispatch_rpc`) and the serving
//! steps (`serve_static`, `serve_nodb`, `serve_db` and their helpers). The
//! port is a tower `Service` installed as the fallback of the top-level axum
//! router (docs/HTTP_DESIGN.md §4); the request flows through
//! `with_request` (the task-local of the Python global `request`).
//!
//! The pieces of werkzeug the file leaned on (`Map.bind_to_environ`,
//! `safe_join`, the `ProxyFix` middleware, the shared-data middleware) are
//! ported here or dropped (docs/HTTP_DESIGN.md §11). `db_list` needs
//! `odoo.modules.db` (unit modules-db) and `initialize` needs the module
//! loader — both are `todo!()`s listed in the status file.

use std::convert::Infallible;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context, Poll};

use http::header::{ACCEPT, CONTENT_SECURITY_POLICY, CONTENT_TYPE, HOST, X_CONTENT_TYPE_OPTIONS};
use http::{HeaderMap, HeaderValue};
use axum::response::IntoResponse;
use once_cell::sync::Lazy;
use regex::Regex;

use odoo::config;
use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;
use odoo_tools::profiler;
use odoo_tools::profiler::CollectorKind;

use crate::dispatcher;
use crate::facade::DEFAULT_MAX_CONTENT_LENGTH;
use crate::requestlib::{HttpRequest, Request, is_cors_preflight, url_encode};
use crate::response::Response;
use crate::root;
use crate::routing_map::converters;
use crate::routing_map::rules::{MatchError, RoutingMap};
use crate::routing_map::{Readonly, Route, RouteArgs, generate_routing_rules};
use crate::session;
use crate::stream::{STATIC_CACHE, Stream};

/// `odoo.evented` (the module global of `odoo/__init__.py`, set by the evented
/// server): only longpolling should run in an evented server. The global lives
/// here until the integrator moves it to the base crate.
pub static EVENTED: AtomicBool = AtomicBool::new(false);

/// The module name pattern of `odoo/modules/module.py`
/// (`MODULE_NAME_RE = re.compile(r'^\w{1,256}$')`; compiled without unicode
/// word characters — the Rust `\w` under unicode makes the repetition exceed
/// the default compiled-size limit, and the module names are ASCII).
static MODULE_NAME_RE: Lazy<Regex> = Lazy::new(|| {
    regex::RegexBuilder::new(r"^\w{1,256}$").unicode(false).build().expect("valid module name regex")
});

// ---------------------------------------------------------------------------
// db_list / db_filter / dispatch_rpc
// ---------------------------------------------------------------------------

/// `db_list(force=False, host=None)`: get the list of available databases.
///
/// - `force`: see `odoo.modules.db.list_dbs`
/// - `host`: the Host used to replace %h and %d in the dbfilters regexp.
///   Taken from the current request when omitted.
///
/// `odoo.modules.db.list_dbs` lives in the odoo-modules crate (unit
/// modules-db), not built by this unit: the list of databases is a `todo!()`
/// (see the status file).
#[allow(unreachable_code)]
pub async fn db_list(force: bool, host: Option<&str>) -> OdooResult<Vec<String>> {
    // Python: `try: dbs = odoo.modules.db.list_dbs(force=force)
    //         except OperationalError: return []`
    let _ = force;
    let _ = host;
    let dbs: Vec<String> = todo!(
        "TODO(port): router.py:83 uses odoo.modules.db.list_dbs (unit modules-db, crate odoo-modules)"
    );
    Ok(db_filter(&dbs, host)?)
}

/// `db_filter(dbs, host=None)`: return the subset of ``dbs`` that match the
/// dbfilter or the dbname server configuration. In case neither are
/// configured, return ``dbs`` as-is.
///
/// - `dbs`: the list of database names to filter.
/// - `host`: the Host used to replace %h and %d in the dbfilters regexp.
///   Taken from the current request when omitted.
///
/// The Python `re.compile` failure raises `re.error` (a 500 through the
/// application); the port returns the error the same way.
///
/// ```text
/// #        host
/// #     -----------
/// # www.example.com:80
/// #     -------
/// #     domain
/// ```
pub fn db_filter(dbs: &[String], host: Option<&str>) -> OdooResult<Vec<String>> {
    let config = config::config();
    if let Some(dbfilter) = &config.db_filter {
        let host = match host {
            Some(host) => host.to_string(),
            // Python: `host = request.httprequest.environ.get('HTTP_HOST', '')`
            None => root::request_opt().and_then(|req| request_host(&req)).unwrap_or_default(),
        };
        // `host.partition(':')[0]`, then `host.removeprefix('www.')`
        let host = host.split_once(':').map_or(host.as_str(), |(host, _)| host);
        let host = host.strip_prefix("www.").unwrap_or(host);
        let domain = host.split('.').next().unwrap_or("");

        let dbfilter_re = Regex::new(&format!(
            "^(?:{})",
            dbfilter.replace("%h", &regex::escape(host)).replace("%d", &regex::escape(domain))
        ))
        .map_err(|e| OdooError::internal(format!("invalid dbfilter {dbfilter:?}: {e}")))?;
        // Python `re.match`: anchored at the start, the rest of the name may
        // follow
        return Ok(dbs.iter().filter(|db| dbfilter_re.is_match(db)).cloned().collect());
    }

    if let Some(db_names) = &config.db_name {
        // In case --db-filter is not provided and --database is passed, Odoo
        // will use the value of --database as a comma separated list of
        // exposed databases.
        let exposed: std::collections::BTreeSet<&String> = db_names.iter().collect();
        let mut filtered: Vec<String> =
            dbs.iter().filter(|db| exposed.contains(db)).cloned().collect();
        filtered.sort();
        filtered.dedup();
        return Ok(filtered);
    }

    Ok(dbs.to_vec())
}

/// The RPC entry points of `odoo.service` (`common`, `model`, `db`), which
/// live in the odoo-service crate — a crate *above* odoo-http. The cycle is
/// cut with this hook, set once at server start
/// (`odoo_http::router::set_rpc_services`, docs/HTTP_DESIGN.md §6); the
/// service unit implements it (e.g. `ModelRpcServices`).
pub trait RpcServices: Send + Sync {
    /// `dispatch(method, params)` of the service module, in the boxed-Send
    /// future form so the trait stays object-safe.
    fn call<'a>(
        &'a self,
        service: &'a str,
        method: &'a str,
        args: &'a [Value],
    ) -> Pin<Box<dyn Future<Output = OdooResult<Value>> + Send + 'a>>;
}

/// The registered RPC services (`set_rpc_services`, once at server start).
static RPC_SERVICES: OnceLock<Arc<dyn RpcServices>> = OnceLock::new();

/// Register the RPC services hook (docs/HTTP_DESIGN.md §6).
pub fn set_rpc_services(services: Arc<dyn RpcServices>) {
    let _ = RPC_SERVICES.set(services);
}

/// The registered RPC services, when set.
pub fn rpc_services() -> Option<Arc<dyn RpcServices>> {
    RPC_SERVICES.get().cloned()
}

/// `dispatch_rpc(service_name, method, params)`: perform a RPC call.
///
/// - `service_name`: either "common" or "object" (`odoo.service.model`);
/// - `method`: the method name of the given service to execute;
/// - `args`: the positional arguments of the method call (the Python
///   `params` mapping, as the service units consume them).
///
/// Python removes the request from the worker thread to simulate that the
/// call does not come from HTTP (`request_var.set(None)`,
/// `threading.current_thread().uid = None`); a task-local cannot be unset
/// inside its own scope, so the service implementations reset the ambient
/// RPC info themselves (see the status file).
pub async fn dispatch_rpc(service_name: &str, method: &str, args: &[Value]) -> OdooResult<Value> {
    if service_name != "object" && service_name != "common" {
        return Err(OdooError::internal(format!("Invalid service name: {service_name}")));
    }
    let services = rpc_services().ok_or_else(|| {
        OdooError::internal("no RPC services registered (set_rpc_services, at server start)")
    })?;
    services.call(service_name, method, args).await
}

// ---------------------------------------------------------------------------
// RegistryError
// ---------------------------------------------------------------------------

/// The message prefix standing for the `RegistryError` exception (the port's
/// error type has no dedicated variant; `serve_db` wraps the ORM failures
/// into it and `serve` recognizes it to fall back to the database-free
/// serving — see the status file).
const REGISTRY_ERROR_PREFIX: &str = "Cannot get registry";

/// `RegistryError(f"Cannot get registry {request.db}")`.
fn registry_error(db: &str) -> OdooError {
    OdooError::internal(format!("{REGISTRY_ERROR_PREFIX} {db}"))
}

/// `isinstance(exc, RegistryError)`.
fn is_registry_error(error: &OdooError) -> bool {
    matches!(error, OdooError::Internal(message) if message.starts_with(REGISTRY_ERROR_PREFIX))
}

/// `psycopg2.errors.ReadOnlySqlTransaction` (SQLSTATE 25006): a read-only
/// cursor was used for a write.
fn is_read_only_sql_transaction(error: &OdooError) -> bool {
    matches!(error, OdooError::Sql(sql) if sql.code == "25006")
}

// ---------------------------------------------------------------------------
// Application
// ---------------------------------------------------------------------------

/// Odoo application (`Odoo WSGI application`); the tower service installed as
/// the fallback of the top-level axum router (docs/HTTP_DESIGN.md §4).
///
/// See also: <https://www.python.org/dev/peps/pep-3333>
#[derive(Default)]
pub struct Application {
    /// `nodb_routing_map` (`functools.cached_property`).
    nodb_routing_map: OnceLock<RoutingMap>,
    /// The routing maps per database (the `ormcache('key')` of
    /// `ir.http.routing_map`; the port caches them here because a model
    /// method cannot return a routing map).
    db_routing_maps: Mutex<indexmap::IndexMap<String, Arc<RoutingMap>>>,
}

/// `root = Application()` (router.py:326): the module-level application. The
/// port keeps it behind a `OnceLock` and hands out clones of the `Arc`.
static ROOT: OnceLock<Arc<Application>> = OnceLock::new();

/// The global `root` of the Python module.
pub fn root() -> Arc<Application> {
    ROOT.get_or_init(|| Arc::new(Application::default())).clone()
}

impl Application {
    /// `initialize()`: initialize the application.
    ///
    /// This is to be called when setting up a WSGI application after
    /// initializing the configuration values. Python calls
    /// `initialize_sys_path()` (odoo.modules.module) and
    /// `load_server_wide_modules()` (odoo.service.server) — both are
    /// server-start steps of other units (see the status file).
    pub fn initialize(&self) {
        todo!(
            "TODO(port): router.py:170 uses odoo.modules.module.initialize_sys_path \
             and odoo.service.server.load_server_wide_modules (units modules-graph / service-server)"
        );
    }

    /// `static_path(module_name)`: map module names to their absolute
    /// ``static`` path on the file system.
    ///
    /// Python reads `Manifest.for_addon(module_name).static_path`; the
    /// Manifest of odoo.modules.module is not built by this unit, so the port
    /// searches the addons paths for `<module>/static`. Deviation: the
    /// `installable or assets` manifest condition is not evaluated and the
    /// manifest file is not parsed (see the status file).
    pub fn static_path(&self, module_name: &str) -> Option<String> {
        if !MODULE_NAME_RE.is_match(module_name) {
            // invalid module name
            return None;
        }
        let config = config::config();
        for addons_dir in &config.addons_path {
            let static_path = Path::new(addons_dir).join(module_name).join("static");
            if static_path.is_dir() {
                return Some(static_path.to_string_lossy().into_owned());
            }
        }
        None
    }

    /// `get_static_file(url, host='')`: get the full-path of the file if the
    /// url resolves to a local static file, otherwise return None.
    ///
    /// Without the second host parameters, ``url`` must be an absolute path,
    /// others URLs are considered faulty.
    ///
    /// With the second host parameters, ``url`` can also be a full URI and the
    /// authority found in the URL (if any) is validated against the given
    /// ``host``.
    pub fn get_static_file(&self, url: &str, host: &str) -> Option<String> {
        // `netloc, path = urlparse(url)[1:3]`
        let (netloc, path) = split_url_netloc_path(url);
        // `path = os.path.normpath(os.path.normcase(path))`
        let path = normpath_normcase(&path);
        // `path_netloc, module, static, resource = path.split(os.sep, 3)`
        let sep = std::path::MAIN_SEPARATOR;
        let parts: Vec<&str> = path.splitn(4, sep).collect();
        let [path_netloc, module, static_, resource] = parts.as_slice() else {
            return None;
        };

        if (netloc.as_deref().is_some_and(|netloc| !netloc.is_empty()) && netloc.as_deref() != Some(host))
            || (!path_netloc.is_empty() && *path_netloc != host)
        {
            return None;
        }

        if !(*static_ == "static" && !resource.is_empty()) {
            return None;
        }

        let static_path = self.static_path(module)?;
        // `file_path(opj(static_path, resource))`; FileNotFoundError → None.
        // The `file_path` of odoo-tools keeps absolute paths inside the known
        // addons paths, which is the traversal protection here.
        odoo_tools::misc::paths::file_path(
            &format!("{static_path}{sep}{resource}"),
            &[],
            &[],
            true,
        )
        .ok()
        .map(|path| path.to_string_lossy().into_owned())
    }

    /// `nodb_routing_map` (`functools.cached_property`): the routing map of
    /// the database-free environment, built from the routes of `''` and of
    /// the server-wide modules, `auth='none'` only.
    pub fn nodb_routing_map(&self) -> OdooResult<&RoutingMap> {
        if let Some(map) = self.nodb_routing_map.get() {
            return Ok(map);
        }
        let mut nodb_routing_map = RoutingMap::new(false);
        // `werkzeug.routing.Map(strict_slashes=False, converters=None)`: the
        // default converters, without the ir.http ones
        let converters = converters::default_converters();
        let mut modules: Vec<String> = vec![String::new()];
        modules.extend(config::config().server_wide_modules.iter().cloned());
        for (url, endpoint) in generate_routing_rules(&modules, true, None) {
            nodb_routing_map.add(&url, endpoint, &converters)?;
        }
        let _ = self.nodb_routing_map.set(nodb_routing_map);
        Ok(self.nodb_routing_map.get().expect("nodb routing map just set"))
    }

    /// `get_db_router(db)`: the routing map serving `db` — the nodb map when
    /// there is no database, else the map of the installed modules of its
    /// registry (Python: `request.env['ir.http'].routing_map()`; the model
    /// method cannot return a routing map, so the port builds it here and
    /// caches it per database like the ormcache does).
    pub async fn get_db_router(&self, request: &Request) -> OdooResult<Arc<RoutingMap>> {
        let db = request.db().filter(|db| !db.is_empty());
        let Some(db) = db else {
            return Ok(Arc::new(self.nodb_routing_map()?.clone()));
        };
        if let Some(map) = self.db_routing_maps.lock().expect("db routing maps lock").get(&db) {
            return Ok(map.clone());
        }
        let registry = request
            .registry()
            .ok_or_else(|| OdooError::internal("no registry on this request (set by serve_db)"))?;
        // `registry._init_modules.union(odoo.tools.config['server_wide_modules'])`,
        // sorted
        let mut modules = registry.modules.clone();
        modules.extend(config::config().server_wide_modules.iter().cloned());
        modules.sort();
        modules.dedup();

        // `werkzeug.routing.Map(strict_slashes=False, converters=self._get_converters())`
        let mut routing_map = RoutingMap::new(false);
        let converters = converters::base_converters();
        for (url, endpoint) in generate_routing_rules(&modules, false, Some(&converters)) {
            routing_map.add(&url, endpoint, &converters)?;
        }
        let routing_map = Arc::new(routing_map);
        self.db_routing_maps
            .lock()
            .expect("db routing maps lock")
            .insert(db, routing_map.clone());
        Ok(routing_map)
    }

    /// `set_csp(response)`: the `X-Content-Type-Options` header, and the
    /// `Content-Security-Policy` for the images that do not have one.
    pub fn set_csp(&self, response: &mut Response) {
        response.headers_mut().insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));

        if response.headers().contains_key(CONTENT_SECURITY_POLICY) {
            return;
        }

        let content_type =
            response.headers().get(CONTENT_TYPE).and_then(|value| value.to_str().ok()).unwrap_or("");
        if !content_type.starts_with("image/") {
            return;
        }

        response.headers_mut().insert(
            CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'none'; form-action 'none'"),
        );
    }

    /// `__call__(environ, start_response)`: the WSGI application entry point,
    /// as a tower service serving the axum request and returning the response.
    ///
    /// The task-local `request` is set for the whole call tree
    /// (`request_var.set(request)`), the errors are logged here so the
    /// traceback starts with `__call__`, and the response of
    /// `dispatcher.handle_error` is returned for them.
    pub async fn serve(
        &self,
        http_request: http::Request<axum::body::Body>,
    ) -> axum::response::Response {
        let (mut parts, body) = http_request.into_parts();
        // The WSGI server reads the body lazily under the size limits of
        // _facade.py; the port buffers it at the door with the default limit
        // (the per-route lowering still applies to the form parsing of
        // http-core, see the status file).
        let body = match axum::body::to_bytes(body, DEFAULT_MAX_CONTENT_LENGTH as usize).await {
            Ok(bytes) => bytes,
            Err(_) => return request_entity_too_large().into_response(),
        };

        // `if config['proxy_mode'] and environ.get("HTTP_X_FORWARDED_HOST"):
        //  ProxyFix(fake_app)(environ, fake_start_response)` — the environ
        // rewrite of the middleware (x_for=1, x_proto=1, x_host=1)
        let mut remote_addr = None;
        if config::config().proxy_mode && parts.headers.contains_key("x-forwarded-host") {
            if let Some(host) = forwarded_last(&parts.headers, "x-forwarded-host") {
                if let Ok(value) = HeaderValue::from_str(&host) {
                    parts.headers.insert(HOST, value);
                }
            }
            remote_addr = forwarded_last(&parts.headers, "x-forwarded-for");
        }
        let request =
            Request::new(HttpRequest::new(http::Request::from_parts(parts, body), remote_addr));

        // `request_reset = request_var.set(request)` — the whole call tree
        // runs inside the task-local.
        root::with_request(request.clone(), async move {
            let response = self.process(&request).await;
            match response {
                Ok(response) => response,
                Err(error) => self.error_response(&request, error).await,
            }
        })
        .await
        .into_response()
    }

    /// The `try` body of `__call__` (router.py:273-297): the session and the
    /// database, then static files, the database-free serving or the ORM.
    async fn process(&self, request: &Request) -> OdooResult<Response> {
        set_session_and_dbname(request).await?;

        if self.get_static_file(&request.path(), "").is_some() {
            serve_static(request).await
        } else if request.db().is_some_and(|db| !db.is_empty()) {
            // `with _get_profiler_context_manager(request): response =
            //  serve_db(request)`
            let mut profiler = profiler_context_manager(request);
            if let Some(profiler) = profiler.as_mut() {
                profiler.enter();
            }
            let result = serve_db(request).await;
            if let Some(profiler) = profiler.as_mut() {
                profiler.exit();
            }
            match result {
                Ok(response) => Ok(response),
                Err(error) if is_registry_error(&error) => {
                    log::warn!("Database or registry unusable, trying without ({error})");
                    // `request.db = None; logout(request.session)` — the port
                    // represents "no database" with the empty string (see the
                    // status file).
                    request.set_db("");
                    let mut session = request.session();
                    session::logout(&mut session, false).await?;
                    request.set_session(session);
                    if ensure_db_protected_path(&request.path()) {
                        // ensure_db() protected routes, remove ?db= from the
                        // query string
                        let path = request.path();
                        let mut args_nodb = request.http_args();
                        args_nodb.shift_remove("db");
                        request.reroute(&path, Some(&url_encode(&args_nodb)))?;
                    }
                    serve_nodb(request).await
                }
                Err(error) => Err(error),
            }
        } else {
            serve_nodb(request).await
        }
    }

    /// The `except Exception` of `__call__` (router.py:300-320): log the
    /// error, then render it through the dispatcher (`exc.error_response`).
    async fn error_response(&self, request: &Request, error: OdooError) -> Response {
        // `if hasattr(exc, 'loglevel'): ...` — the port's error type has no
        // loglevel attribute. The HTTPExceptions pass silently, the session
        // expirations are info, the user errors warnings, the rest is an
        // exception log.
        if session::is_session_expired(&error) {
            log::info!("{error}");
        } else if error.http_status() != 500 {
            // HTTPException (`elif isinstance(exc, HTTPException): pass`) and
            // the user errors (`AccessError` / `UserError` → warning)
            if error.is_user_error() {
                log::warn!("{error}");
            }
        } else {
            log::error!("Exception during request handling.: {error:?}");
        }

        // `if not hasattr(exc, 'error_response'): exc.error_response =
        //  request.dispatcher.handle_error(...)` — the port has no cached
        // responses on the errors: always computed here.
        let dispatcher =
            request.dispatcher().unwrap_or_else(|_| Arc::new(dispatcher::HttpDispatcher));
        match dispatcher.handle_error(request, error).await {
            Ok(response) => response,
            Err(error) => internal_error_response(&error),
        }
    }

    /// The tower `Service::poll_ready`: the application is always ready (kept
    /// as a plain method; the `Service` impl is on `Arc<Application>`).
    pub fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }
}

/// The tower service of the application (docs/HTTP_DESIGN.md §4):
/// `impl Service<Request<Body>, Response = Response<BoxBody>, Error =
/// Infallible>`. A newtype over `Arc<Application>` — the orphan rule refuses
/// the impl on the `Arc` itself, and the serving future owns the application
/// (`Router::fallback_service(ApplicationService(root()))`).
pub struct ApplicationService(pub Arc<Application>);

impl tower::Service<http::Request<axum::body::Body>> for ApplicationService {
    type Response = axum::response::Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: http::Request<axum::body::Body>) -> Self::Future {
        let this = self.0.clone();
        Box::pin(async move { Ok(this.serve(req).await) })
    }
}

impl From<Arc<Application>> for ApplicationService {
    fn from(application: Arc<Application>) -> ApplicationService {
        ApplicationService(application)
    }
}

/// The `Host` header of the request (the Python code reads the `HTTP_HOST`
/// key of the WSGI environ; `Request.httprequest.host`).
fn request_host(request: &Request) -> Option<String> {
    request.httprequest().host()
}

/// The paths of the `ensure_db()`-protected routes of the RegistryError
/// fallback (router.py:287-290).
fn ensure_db_protected_path(path: &str) -> bool {
    path.starts_with("/odoo/")
        || matches!(path, "/odoo" | "/web" | "/web/login" | "/test_http/ensure_db")
}

// ---------------------------------------------------------------------------
// Serving steps
// ---------------------------------------------------------------------------

/// `serve_static(request)`: serve a static file from the file system.
pub async fn serve_static(request: &Request) -> OdooResult<Response> {
    // `module, _, path = request.httprequest.path[1:].partition('/static/')`
    let path_info = request.path();
    let path_info = path_info.strip_prefix('/').unwrap_or(&path_info);
    let (module, path) = match path_info.split_once("/static/") {
        Some((module, path)) => (module.to_string(), path.to_string()),
        None => (path_info.to_string(), String::new()),
    };

    let directory = root()
        .static_path(&module)
        .ok_or_else(|| OdooError::missing(format!("Module \"{module}\" not found.\n")))?;

    let served: OdooResult<Response> = async {
        // `filepath = safe_join(directory, path)` — None escapes the module
        let filepath = safe_join(&directory, &path)
            .ok_or_else(|| OdooError::internal(format!("unsafe static path {path:?}")))?;
        let debug = session_debug_contains(request, "assets")
            && !request
                .header("user-agent")
                .is_some_and(|agent| agent.contains(" wkhtmltopdf "));
        let mut stream = Stream::from_path(&filepath, &[], true)?;
        // `get_response(max_age=0 if debug else STATIC_CACHE,
        //  content_security_policy=None)`
        stream.max_age = Some(if debug { 0 } else { STATIC_CACHE });
        let mut res = stream.get_response(request, None, None, None).await?;
        root().set_csp(&mut res);
        Ok(res)
    }
    .await;

    match served {
        Ok(response) => Ok(response),
        // `except OSError:  # cover both missing file and invalid permissions
        //  raise NotFound(f'File "{path}" not found in module {module}.')`
        Err(_) => Err(OdooError::missing(format!(
            "File \"{path}\" not found in module {module}.\n"
        ))),
    }
}

/// `serve_nodb(request)`: dispatch the request to its matching controller in
/// a database-free environment.
pub async fn serve_nodb(request: &Request) -> OdooResult<Response> {
    let application = root();
    let router = application.nodb_routing_map()?;
    let matched = router.match_route(
        request.method().as_str(),
        &request.path(),
        request_host(request).as_deref(),
    );
    let (rule, args) = match matched {
        Ok(matched) => matched,
        Err(MatchError::NotFound) => {
            // Python: `with file_open(f'{__file__}/../not_found_nodb.html')
            //  as f: exc.response = Response(f.read(), status=exc.code,
            //  mimetype='text/html')` — the port returns the plain 404 for
            // the dispatcher to render: an `OdooError` cannot carry the page
            // (see the status file).
            return Err(request.not_found(None));
        }
        Err(MatchError::Conversion(error)) => return Err(error),
        Err(other) => return Err(match_error_to_odoo_error(other)),
    };
    if let Err(response) = set_request_dispatcher(request, &rule) {
        // Valid response returned via werkzeug.exceptions.abort
        // (UnsupportedMediaType with its ready response)
        return Ok(response);
    }
    let dispatcher = request.dispatcher()?;
    dispatcher.pre_dispatch(request, &rule, &args).await?;
    let response = dispatcher.dispatch(request, &rule, args).await?;
    let response = dispatcher.post_dispatch(request, response).await?;
    Ok(response)
}

/// The serve function `serve_db` builds from the match (the
/// `functools.partial` of the Python code): dispatch the matched controller,
/// or serve the ir.http fallback.
enum ServeFunc {
    /// `serve_ir_http(request, rule, args)`.
    IrHttp { rule: Route, args: RouteArgs },
    /// `_serve_ir_http_fallback(request, not_found)`.
    Fallback { not_found: OdooError },
}

/// `serve_db(request)`: load the ORM and use it to process the request.
pub async fn serve_db(request: &Request) -> OdooResult<Response> {
    // reuse the same cursor for building, checking the registry, for matching
    // the controller endpoint and serving the data
    let result: OdooResult<Response> = async move {
        //
        // Python catches (AttributeError, OperationalError, ProgrammingError)
        // and wraps them into RegistryError; the port wraps every failure of
        // the block.
        let db = request.db().unwrap_or_default();
        let registry = Registry::get_or_new(&db).map_err(|_| registry_error(&db))?;
        let readonly = config::config().has_db_replica() || request.bearer_readonly();
        let cr = registry.cursor(readonly).await.map_err(|_| registry_error(&db))?;
        let session = request.session();
        let env = Environment::new(
            cr.clone(),
            session.uid_opt().unwrap_or(0),
            session.context().cloned().unwrap_or_default(),
            false,
            registry.clone(),
        )
        .map_err(|_| registry_error(&db))?;
        request.set_env(env.clone());
        // `request.update_context(host_id=request.env['ir.http']
        //  ._get_host_id_from_domain(request.httprequest.host))`
        let host = request_host(request).unwrap_or_default();
        let host_id = env
            .model("ir.http")
            .call("_get_host_id_from_domain", &[Value::from(host)], &Object::new())
            .await
            .map_err(|_| registry_error(&db))?;
        let host_id = match host_id {
            Ret::Value(value) => value,
            _ => null,
        };
        request.update_context(vals! {"host_id": host_id})?;
        request.set_registry(env.registry().clone());

        // find the controller endpoint to use
        //
        // Python: `request.registry['ir.http']._match(request.httprequest.path)`
        // — the model method cannot return the matched rule; the port builds
        // the routing map (get_db_router) and matches like `ir.http._match`
        // does (routing_map().bind_to_environ(environ).match(path_info)).
        let router = root().get_db_router(request).await?;
        let matched = router.match_route(
            request.method().as_str(),
            &request.path(),
            request_host(request).as_deref(),
        );
        let (serve_readonly, serve_func): (bool, ServeFunc) = match matched {
            Ok((rule, args)) => {
                // a controller endpoint matched -> dispatch it the request
                if let Err(response) = set_request_dispatcher(request, &rule) {
                    // UnsupportedMediaType with its ready response
                    return Ok(response);
                }
                (
                    endpoint_readonly(request, &rule, &args),
                    ServeFunc::IrHttp { rule, args },
                )
            }
            Err(MatchError::NotFound) => {
                // no controller endpoint matched -> fallback or 404
                (
                    true,
                    ServeFunc::Fallback { not_found: request.not_found(None) },
                )
            }
            Err(MatchError::Conversion(error)) => return Err(error),
            Err(other) => return Err(match_error_to_odoo_error(other)),
        };

        // update the parent cache for the route mapping to make it available
        // as soon as possible and don't lose it if there are invalidations
        //
        // Python: `for layer in request.env.transaction.ormcaches__.values():
        //  layer.update_parent()` — the transaction's ormcaches are private in
        // odoo-orm (unit orm-*), see the status file.
        let _ = request.env()?.transaction();

        // keep on using the RO cursor when a readonly route matched, and for
        // serve fallback
        //
        // `retrying(serve_func, env=request.env)` — crate::retrying (unit
        // http-dispatch) is not ported yet: the serve function runs once,
        // without the serialization-failure retry loop (see the status file).
        if request.bearer_readonly() || (serve_readonly && cr.is_readonly()) {
            if !cr.is_readonly() {
                return Err(OdooError::internal(
                    "readonly bearer must not use a read/write cursor",
                ));
            }
            match run_serve_func(request, &serve_func).await {
                Ok(response) => return Ok(response),
                Err(error) if is_read_only_sql_transaction(&error) => {
                    if request.bearer_readonly() {
                        return Err(update_served_exception(request, error));
                    }
                    // although the controller is marked read-only, it attempted
                    // a write operation, try again on the primary
                    log::warn!("{error}, retrying with a read/write cursor");
                }
                Err(error) => return Err(update_served_exception(request, error)),
            }
        }

        // we must use a RW cursor when a read/write route matched, or there
        // was a ReadOnlySqlTransaction error
        if request.bearer_readonly() {
            return Err(OdooError::internal(
                "readonly bearer must not use a read/write cursor",
            ));
        }
        let cr = if cr.is_readonly() {
            cr.close().await?;
            match registry.cursor(false).await {
                Ok(cr) => cr,
                // Python: `abort(Response(status=HTTPStatus.SERVICE_UNAVAILABLE))`
                Err(_) => {
                    log::warn!("Cannot open a read/write cursor");
                    return Ok(service_unavailable_response());
                }
            }
        } else {
            // the cursor is already a RW cursor, start a new transaction that
            // will avoid repeatable read serialization errors
            cr.rollback().await?;
            cr
        };
        let env = request.env()?;
        let env = Environment::new(
            cr.clone(),
            env.uid(),
            env.context().clone(),
            env.su(),
            env.registry().clone(),
        )?;
        request.set_env(env);

        run_serve_func(request, &serve_func)
            .await
            .map_err(|error| update_served_exception(request, error))
    }
    .await;

    // `finally: request.env = None; if cr is not None: cr.close()` — the
    // port's Request has no `set_env(None)`, the environment stays on the
    // request (see the status file). The cursors are pooled by odoo::sql_db,
    // closing them returns the connections.
    cr_close_all(request).await;
    result
}

/// The `finally` of serve_db: close the cursor of the request environment
/// (a pooled connection handle).
async fn cr_close_all(request: &Request) {
    if let Ok(env) = request.env() {
        let _ = env.cr().close().await;
    }
}

/// Run the serve function of `serve_db` (the `retrying(serve_func, ...)` call
/// without the retry loop, see `serve_db`).
fn run_serve_func<'a>(
    request: &'a Request,
    serve_func: &'a ServeFunc,
) -> Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>> {
    Box::pin(async move {
        match serve_func {
            ServeFunc::IrHttp { rule, args } => serve_ir_http(request, rule, args).await,
            ServeFunc::Fallback { not_found } => serve_ir_http_fallback(request, not_found).await,
        }
    })
}

/// The `readonly` of the matched endpoint
/// (`endpoint.routing['readonly']`, or the callable called with
/// `(endpoint.func.__self__, rule, args)`).
fn endpoint_readonly(_request: &Request, rule: &Route, args: &RouteArgs) -> bool {
    match rule.readonly {
        Readonly::Fixed(readonly) => readonly,
        Readonly::Dynamic(readonly) => readonly(rule, args),
    }
}

/// `_get_profiler_context_manager(request)`: get a profiler when the
/// profiling is enabled and the requested URL is profile-safe. Otherwise, get
/// a context-manager that does nothing (`None` here).
fn profiler_context_manager(request: &Request) -> Option<profiler::Nested> {
    let session = request.session();
    let profile_session =
        session.0.get("profile_session").and_then(Value::as_str).map(str::to_string);
    if !(profile_session.is_some() && request.db().is_some_and(|db| !db.is_empty())) {
        return None;
    }
    let expiration = session.0.get("profile_expiration").and_then(Value::as_str).unwrap_or("");
    let now = chrono::Local::now().naive_local().format("%Y-%m-%d %H:%M:%S%.6f").to_string();
    if !expiration.is_empty() && expiration < now.as_str() {
        // avoid having session profiling for too long if user forgets to
        // disable profiling
        let mut session = request.session();
        session.set("profile_session", null);
        request.set_session(session);
        log::warn!("Profiling expiration reached, disabling profiling");
    } else if request.path().contains("set_profiling") {
        log::debug!("Profiling disabled on set_profiling route");
    } else if request.path().starts_with("/websocket") {
        log::debug!("Profiling disabled for websocket");
    } else if EVENTED.load(Ordering::Relaxed) {
        // only longpolling should be in a evented server, but this is an
        // additional safety
        log::debug!("Profiling disabled for evented server");
    } else {
        let collectors: Vec<CollectorKind> = session
            .0
            .get("profile_collectors")
            .and_then(Value::as_slice)
            .map(|collectors| {
                collectors
                    .iter()
                    .filter_map(|collector| collector.as_str())
                    .filter_map(CollectorKind::make)
                    .collect()
            })
            .unwrap_or_default();
        let params =
            session.0.get("profile_params").and_then(Value::as_object).cloned().unwrap_or_default();
        // `Profiler(...)._get_cm_proxy()`
        let nested = profiler::Profiler::new(
            Some(collectors),
            request.db(),
            profile_session,
            Some(request.full_path()),
            false,
            Some(params),
            false,
        )
        ._get_cm_proxy();
        return Some(nested);
    }
    None
}

/// `_set_session_and_dbname(request)`: load the session of the request and
/// guess the database from the session, the `X-Odoo-Database` header or the
/// monodb of the deployment.
pub async fn set_session_and_dbname(request: &Request) -> OdooResult<()> {
    // `sid = request.httprequest.cookies.get('session_id', '')`
    let sid = request
        .cookies()
        .await
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut session = session::session_store().get(&sid, true);

    for (key, val) in session::get_default_session() {
        session.setdefault(&key, val);
    }
    let lang_set = session
        .context()
        .and_then(|context| context.get("lang"))
        .is_some_and(Value::is_truthy);
    if !lang_set {
        session.context_mut()?.insert("lang".into(), Value::from(request.default_lang()));
    }

    let mut dbname: Option<String> = None;
    let host = request_host(request).unwrap_or_default();
    let header_dbname = request.header("x-odoo-database");
    let session_db = session.db().as_str().map(str::to_string).filter(|db| !db.is_empty());
    if let Some(session_db) = &session_db {
        if !db_filter(&[session_db.clone()], Some(&host))?.is_empty() {
            dbname = Some(session_db.clone());
            if header_dbname.is_some() && header_dbname.as_deref() != Some(session_db.as_str()) {
                return Err(OdooError::access(
                    "Cannot use both the session_id cookie and the x-odoo-database header.",
                ));
            }
        }
    } else if let Some(header_dbname) = &header_dbname {
        session.set_can_save(false); // stateless
        if !db_filter(&[header_dbname.clone()], Some(&host))?.is_empty() {
            dbname = Some(header_dbname.clone());
        }
    } else {
        let all_dbs = db_list(true, Some(&host)).await?;
        if all_dbs.len() == 1 {
            dbname = all_dbs.into_iter().next(); // monodb
        }
    }

    if session.db().as_str().map(str::to_string) != dbname {
        if session_db.is_some() {
            log::warn!(
                "Logged into database {:?}, but dbfilter rejects it; logging session out.",
                session_db
            );
            session::logout(&mut session, false).await?;
        }
        session.set_db(dbname.clone().map(Value::from).unwrap_or(null));
    }

    session.set_is_dirty(false);
    request.set_session(session.clone());
    request.set_session_id(session.sid().to_string());
    // Python: `request.db = dbname` — None is the empty string on the port
    // (see the status file).
    request.set_db(dbname.unwrap_or_default());
    // Python: `threading.current_thread().req_ident = ('session',
    //  request.session.sid[:8])` — dropped with the thread globals (see the
    // status file).
    Ok(())
}

/// `_set_request_dispatcher(request, rule)`: choose the dispatcher serving the
/// route type and check that it accepts the request.
///
/// Python raises `UnsupportedMediaType(response=res)` — an exception with a
/// ready response; the port returns the response through
/// `Result<(), Response>` (see the status file).
fn set_request_dispatcher(request: &Request, endpoint: &Route) -> Result<(), Response> {
    // `dispatcher_cls = _dispatchers[routing['type']]`
    let dispatcher = dispatcher::dispatcher_for(endpoint.type_);
    if !is_cors_preflight(request, endpoint) && !dispatcher.is_compatible_with(request) {
        let compatible_dispatchers: Vec<&'static str> = dispatcher::dispatchers()
            .iter()
            .filter(|(_, constructor)| constructor().is_compatible_with(request))
            .map(|(routing_type, _)| *routing_type)
            .collect();
        let e = format!(
            "Request inferred type is compatible with [{}] but {:?} is type={:?}.\n\n\
             Please verify the Content-Type request header and try again.",
            compatible_dispatchers.join(", "),
            endpoint.path,
            endpoint.type_.routing_type(),
        );
        // werkzeug doesn't let us add headers to UnsupportedMediaType so use
        // the following (ugly) to still achieve what we want
        let mut res = Response::with(
            format!(
                "<!doctype html>\n<html lang=en>\n<title>415 Unsupported Media Type</title>\n\
                 <h1>Unsupported Media Type</h1>\n<p>{}</p>\n",
                e.replace('\n', "<br>")
            ),
            415,
            HeaderMap::new(),
        );
        let accept = dispatcher.mimetypes().join(", ");
        if let Ok(value) = HeaderValue::from_str(&accept) {
            res.headers_mut().insert(ACCEPT, value);
        }
        return Err(res);
    }
    request.set_dispatcher(dispatcher);
    Ok(())
}

/// `_update_served_exception(request, exc)`: Python attaches the response of
/// `ir.http._handle_error` to the exception (`exc.error_response`) — and
/// `_handle_error` is `request.dispatcher.handle_error(exception)` in base.
/// The port renders the errors once, at the door of `serve()`, so the
/// function only keeps the concealment call (`conceal_debug_traceback
/// .without_traceback_if_concealed`); the attachment is unrepresentable on
/// the error type (see the status file).
fn update_served_exception(_request: &Request, error: OdooError) -> OdooError {
    dispatcher::ConcealDebugTraceback::without_traceback_if_concealed(&error).clone()
}

/// `_serve_ir_http_fallback(request, not_found)`: called when no controller
/// match the request path. Delegate to ``ir.http._serve_fallback`` to give
/// modules the opportunity to find an alternative way to serve the request.
/// In case no module provided a response, a generic 404 - Not Found page is
/// returned.
async fn serve_ir_http_fallback(request: &Request, _not_found: &OdooError) -> OdooResult<Response> {
    let ir_http = ir_http_model(request)?;
    // `request.params = request.get_http_params()`
    let params = request.get_http_params().await?;
    request.set_params(params);
    // `request.registry['ir.http']._authenticate_explicit({'auth': 'public'})`
    ir_http.call("_authenticate_explicit", &[v!({"auth": "public"})], &Object::new()).await?;
    // `response = request.registry['ir.http']._serve_fallback()`
    let ret = ir_http.call("_serve_fallback", &[], &Object::new()).await?;
    let has_response = match &ret {
        Ret::Value(value) => value.is_truthy(),
        Ret::Records(_) => true,
        Ret::None => false,
    };
    if has_response {
        // Python: `request.registry['ir.http']._post_dispatch(response);
        //  return response` — the model method cannot return a `Response`
        // through the ORM calling convention (docs/HTTP_DESIGN.md §4, the
        // same shape problem as `_redirect`): a fallback response is a
        // `todo!` until a hook exists (see the status file).
        todo!(
            "TODO(port): router.py:586 ir.http._serve_fallback returned a response the \
             ORM calling convention cannot carry (integrator: response hook)"
        );
    }

    // `no_fallback = NotFound(); no_fallback.error_response =
    //  ir.http._handle_error(no_fallback); raise no_fallback` — the
    // `_handle_error` of base is `request.dispatcher.handle_error(exception)`,
    // which `serve()` runs on the returned error.
    Err(request.not_found(None))
}

/// `serve_ir_http(request, rule, args)`: called when a controller match the
/// request path. Delegate to ``ir.http`` to serve a response.
///
/// The model methods receive the routing dict of the rule where Python passes
/// the endpoint/rule objects (`rule.endpoint` is a dict-like carrying
/// `routing`); the calling convention is owned by the base addon port (see
/// the status file).
async fn serve_ir_http(request: &Request, rule: &Route, args: &RouteArgs) -> OdooResult<Response> {
    let ir_http = ir_http_model(request)?;
    // `request.registry['ir.http']._authenticate(rule.endpoint)`
    ir_http.call("_authenticate", &[Value::Object(rule.routing_dict())], &Object::new()).await?;
    // `request.registry['ir.http']._pre_dispatch(rule, args)`
    ir_http
        .call(
            "_pre_dispatch",
            &[Value::Object(rule.routing_dict()), Value::Object(args.path.clone())],
            &Object::new(),
        )
        .await?;
    // `response = request.dispatcher.dispatch(rule.endpoint, args)`
    let dispatcher = request.dispatcher()?;
    let response = dispatcher.dispatch(request, rule, args.clone()).await?;
    // `request.registry['ir.http']._post_dispatch(response)` — the base
    // implementation is `request.dispatcher.post_dispatch(response)`; addon
    // overrides are dropped with the calling convention (see the status
    // file).
    dispatcher.post_dispatch(request, response).await
}

/// The `ir.http` model of the request environment
/// (`request.registry['ir.http']`).
fn ir_http_model(request: &Request) -> OdooResult<Records> {
    request.env()?.try_model("ir.http")
}

/// `MatchError` → `OdooError` for the errors that bubble out of the serving
/// (the `NotFound` keeps its 404; the port has no variants for 405/308/400 —
/// they render as 500, see the status file).
fn match_error_to_odoo_error(error: MatchError) -> OdooError {
    match &error {
        MatchError::NotFound => OdooError::missing(error.to_string()),
        _ => OdooError::internal(error.to_string()),
    }
}

// ---------------------------------------------------------------------------
// Helpers ported from werkzeug / the stdlib
// ---------------------------------------------------------------------------

/// `'assets' in request.session.debug`: the `debug` of the session is a set
/// in Python (built from the `debug` request parameter); the port keeps the
/// comma-separated string or list shape the session module saves.
fn session_debug_contains(request: &Request, mode: &str) -> bool {
    let debug = request.session().debug();
    match &debug {
        Value::Array(values) => values.iter().any(|value| value.as_str() == Some(mode)),
        value => value.to_string().split(',').any(|part| part.trim() == mode),
    }
}

/// `werkzeug.security.safe_join(directory, path)`: join an untrusted path to a
/// base directory, `None` when the path escapes it (absolute path, drive
/// letter, or a `..` segment — the port rejects every `..` segment, which is
/// strictly safer than the werkzeug prefix checks, see the status file).
fn safe_join(directory: &str, path: &str) -> Option<String> {
    if path.starts_with('/') || path.starts_with('\\') || is_drive_path(path) {
        return None;
    }
    if path.split(['/', '\\']).any(|segment| segment == "..") {
        return None;
    }
    let directory = directory.trim_end_matches(['/', '\\']);
    if path.is_empty() {
        return Some(directory.to_string());
    }
    Some(format!("{directory}/{}", path.replace('\\', "/")))
}

/// `os.path.splitdrive(path)[0]` on Windows: `C:` of `C:/x`.
fn is_drive_path(path: &str) -> bool {
    matches!(path.split_once(':'), Some((drive, _)) if drive.len() == 1 && drive.chars().next().is_some_and(|c| c.is_ascii_alphabetic()))
}

/// The netloc and the path of an URL (`urlparse(url)[1:3]`): the authority
/// follows the scheme (`://`) or a `//` prefix.
fn split_url_netloc_path(url: &str) -> (Option<String>, String) {
    let rest = match url.split_once("://") {
        Some((_scheme, rest)) => rest,
        None => url,
    };
    if let Some(after) = rest.strip_prefix("//") {
        let end = after.find(['/', '?', '#']).unwrap_or(after.len());
        let netloc = after[..end].to_string();
        let path = after[end..].to_string();
        return (Some(netloc), path);
    }
    if url.contains("://") {
        // an `authority//path` never happens after a scheme: the authority is
        // `rest` up to the first path character
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        return (Some(rest[..end].to_string()), rest[end..].to_string());
    }
    (None, rest.to_string())
}

/// `os.path.normcase` + `os.path.normpath` on the platform: lowercase and
/// platform separators, `.` and `..` segments resolved, duplicate separators
/// collapsed (the UNC prefix of the Windows normpath is not preserved, see
/// the status file).
fn normpath_normcase(path: &str) -> String {
    use std::path::MAIN_SEPARATOR;
    let path = if MAIN_SEPARATOR == '\\' {
        path.replace('/', "\\").to_lowercase()
    } else {
        path.to_string()
    };
    let absolute = path.starts_with(MAIN_SEPARATOR);
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split(MAIN_SEPARATOR).filter(|segment| !segment.is_empty()) {
        match segment {
            "." => {}
            ".." => {
                // pop unless at the root (the Windows normpath keeps leading
                // `..`s)
                if segments.last().is_some_and(|last| *last != "..") {
                    segments.pop();
                } else if !absolute {
                    segments.push("..");
                }
            }
            segment => segments.push(segment),
        }
    }
    let mut result = String::new();
    if absolute {
        result.push(MAIN_SEPARATOR);
    }
    result.push_str(&segments.join(&MAIN_SEPARATOR.to_string()));
    if result.is_empty() {
        result.push('.'); // normpath('') == '.'
    }
    result
}

/// The last non-empty value of a (possibly repeated) `X-Forwarded-*` header
/// (`ProxyFix(x_for=1, x_host=1)`).
fn forwarded_last(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(name)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| {
            value.split(',').map(str::trim).map(str::to_string).collect::<Vec<_>>()
        })
        .filter(|value| !value.is_empty())
        .next_back()
}

/// The werkzeug `RequestEntityTooLarge` page (413), for the bodies over
/// `DEFAULT_MAX_CONTENT_LENGTH`.
fn request_entity_too_large() -> Response {
    http_error_response(
        413,
        "Request Entity Too Large",
        "the server aborted the request because it exceeds the maximum allowed size",
    )
}

/// The `abort(Response(status=HTTPStatus.SERVICE_UNAVAILABLE))` of serve_db.
fn service_unavailable_response() -> Response {
    http_error_response(503, "Service Unavailable", "the server is unavailable")
}

/// The werkzeug `HTTPException.get_response()` default page, for the statuses
/// the port builds directly (an `OdooError` cannot carry them, see the status
/// file).
fn http_error_response(status: u16, name: &str, description: &str) -> Response {
    let body = format!(
        "<!doctype html>\n<html lang=en>\n<title>{status} {name}</title>\n<h1>{name}</h1>\n\
         <p>{}</p>\n",
        description.replace('\n', "<br>")
    );
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
    Response::with(body, status, headers)
}

/// The fallback of `error_response` when the `handle_error` of the dispatcher
/// fails itself.
fn internal_error_response(error: &OdooError) -> Response {
    http_error_response(
        500,
        "Internal Server Error",
        &format!("{error}\n\nThe server encountered an internal error and was unable to complete your request."),
    )
}

#[cfg(test)]
#[path = "router/tests.rs"]
mod tests;
