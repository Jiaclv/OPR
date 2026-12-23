//! Port of `odoo/http/dispatcher.py` (unit: http-dispatch).
//!
//! [`Dispatcher`] is the contract the request object of unit `http-core` is
//! built on (docs/HTTP_DESIGN.md §5): `Request` stores the
//! `Arc<dyn Dispatcher>` serving it. Unit `http-dispatch` ports the rest of
//! the file around it (`HttpDispatcher`, `JsonRPCDispatcher`, `Json2Dispatcher`,
//! `serialize_exception`, `conceal_debug_traceback`) and must keep the trait's
//! shape.
//!
//! Python instantiates the dispatcher with a weak reference to its request
//! (`self.request`); the port passes the request to every step instead. The
//! default `pre_dispatch` / `post_dispatch` of the Python base class are the
//! trait's default method bodies, inherited by the three dispatchers exactly
//! like the Python inheritance.

use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;

use http::{HeaderMap, HeaderValue, Method};

use odoo::prelude::*;
use odoo_tools::json::scriptsafe;
use odoo_tools::misc::{exception_to_unicode, html_escape};

use crate::requestlib::Request;
use crate::response::{CookieExpiration, Response};
use crate::routing_map::{Route, RouteArgs, RouteType};

/// The future of one dispatcher step.
pub type BoxedDispatch<'a, T> = Pin<Box<dyn Future<Output = OdooResult<T>> + Send + 'a>>;

/// How a request is served: one dispatcher per `type` of route, as the Python
/// classes of `dispatcher.py`. Python instantiates the dispatcher with a weak
/// reference to its request (`self.request`); the port passes the request to
/// every step instead.
pub trait Dispatcher: Send + Sync {
    /// `routing_type`: `'http'`, `'jsonrpc'` or `'json'`.
    fn routing_type(&self) -> RouteType;

    /// `mimetypes`: the content types the dispatcher accepts.
    fn mimetypes(&self) -> &'static [&'static str] {
        &[]
    }

    /// `is_compatible_with(request)`: whether the dispatcher accepts the
    /// request.
    fn is_compatible_with(&self, req: &Request) -> bool;

    /// `pre_dispatch(rule, args)`: prepare the request before its controller
    /// runs (session saving flag, CORS headers, content length limit).
    ///
    /// This method is often overridden in ir.http to extract some info from
    /// the request query-string or headers and to save them in the session or
    /// in the context (the override belongs to the base addon; the default
    /// body below is the Python one).
    fn pre_dispatch<'a>(&'a self, req: &'a Request, rule: &'a Route, args: &'a RouteArgs) -> BoxedDispatch<'a, ()> {
        Box::pin(async move {
            let _ = args;
            // Python: `routing = rule.endpoint.routing`
            //   `self.request.session.can_save &= routing.get('save_session', True)`
            let mut session = req.session();
            let can_save = session.can_save() && rule.save_session.unwrap_or(true);
            session.set_can_save(can_save);
            req.set_session(session);

            // Python: `set_header = self.request.future_response.headers.set`
            //   `cors = routing.get('cors')`
            let cors = rule.cors.filter(|cors| !cors.is_empty());

            if cors.is_some() {
                let allow_origin = cors.unwrap();
                // Python: `'POST' if routing['type'] == JsonRPCDispatcher.routing_type
                //     else ', '.join(routing['methods'] or ['GET', 'POST'])`
                let allow_methods = if rule.type_ == RouteType::JsonRpc {
                    "POST".to_string()
                } else if rule.methods.is_empty() {
                    "GET, POST".to_string()
                } else {
                    rule.methods.join(", ")
                };
                todo!(
                    "TODO(port): dispatcher.py:181 sets Access-Control-Allow-Origin: {allow_origin} \
                     and Access-Control-Allow-Methods: {allow_methods} on request.future_response.headers \
                     (FutureResponse has no header setter; response.rs is read-only in this unit)"
                );
            }

            if cors.is_some() && req.method() == Method::OPTIONS {
                let max_age = CORS_MAX_AGE;
                let allow_headers =
                    "Origin, X-Requested-With, Content-Type, Accept, Authorization, Range";
                todo!(
                    "TODO(port): dispatcher.py:187 sets Access-Control-Max-Age: {max_age} and \
                     Access-Control-Allow-Headers: {allow_headers} on request.future_response.headers, \
                     then aborts with Response(status=204) (no header setter on FutureResponse and no \
                     abort-with-Response channel in the port)"
                );
            }

            // Python: `if 'max_content_length' in routing:`
            if let Some(max_content_length) = rule.routing.get("max_content_length") {
                // Python: `if callable(max_content_length): max_content_length =
                //     max_content_length(rule.endpoint.func.__self__)` — the port's
                // Route contract has no callable for it (see the status file).
                let max_content_length = max_content_length.to_i64().ok_or_else(|| {
                    OdooError::internal(
                        "callable max_content_length has no equivalent in the Route contract",
                    )
                })? as u64;
                // Python: `self.request.httprequest.max_content_length = max_content_length`
                req.set_max_content_length(max_content_length);
            }
            Ok(())
        })
    }

    /// `dispatch(endpoint, args)`: extract the params from the request and call
    /// the endpoint. While it is preferred to override ir.http._pre_dispatch
    /// and ir.http._post_dispatch, this method can be override to have
    /// a tight control over the dispatching.
    fn dispatch<'a>(&'a self, req: &'a Request, endpoint: &'a Route, args: RouteArgs) -> BoxedDispatch<'a, Response>;

    /// `post_dispatch(response)`: manipulate the HTTP response to inject
    /// various headers, also save the session when it is dirty.
    ///
    /// The Python body is three steps, in this order (the session cookie set
    /// by a rotated session must land in `future_response` before the merge):
    /// `save_session(self.request)` (session.rs, ported), the merge of
    /// `request.future_response.headers` into the response headers
    /// ([`extend_future_response_headers`], ported and unit-tested), then
    /// `root.set_csp(response)` (unit http-routing, not compiled in this unit
    /// — the integrator re-wires the call and returns the response).
    fn post_dispatch<'a>(&'a self, req: &'a Request, response: Response) -> BoxedDispatch<'a, Response> {
        Box::pin(async move {
            // Python: `save_session(self.request)`
            crate::session::save_session(req, None).await?;
            let mut response = response;
            // Python: `response.headers.extend(self.request.future_response.headers)`
            extend_future_response_headers(&mut response, req);
            // Python: `from .router import root; root.set_csp(response)` —
            // unit http-routing (router.rs is not compiled in this unit); the
            // integrator replaces this todo with the call and returns the
            // response.
            todo!("TODO(port): dispatcher.py:216 uses router.root.set_csp (unit http-routing)")
        })
    }

    /// `handle_error(exc)`: transform the exception into a valid HTTP response.
    /// Called upon any exception while serving a request.
    fn handle_error<'a>(&'a self, req: &'a Request, error: OdooError) -> BoxedDispatch<'a, Response>;
}

// ---------------------------------------------------------------------------
// Module constants (`CORS_MAX_AGE`, `SAFE_HTTP_METHODS`, `MISSING_CSRF_WARNING`)
// ---------------------------------------------------------------------------

/// The validity duration of a preflight response (`CORS_MAX_AGE`).
pub const CORS_MAX_AGE: u64 = 60 * 60 * 24; // 1 day

/// The HTTP methods that do not require a CSRF validation
/// (`SAFE_HTTP_METHODS`).
pub const SAFE_HTTP_METHODS: [&str; 4] = ["GET", "HEAD", "OPTIONS", "TRACE"];

/// The body of the missing-CSRF warning (`MISSING_CSRF_WARNING`); the Python
/// formats the request path with `%r` on its first line, the port formats the
/// path itself and appends this text.
const MISSING_CSRF_WARNING_BODY: &str = r#"

Odoo URLs are CSRF-protected by default (when accessed with unsafe
HTTP methods). See
https://www.odoo.com/documentation/latest/developer/reference/addons/http.html#csrf
for more details.

* if this endpoint is accessed through Odoo via py-QWeb form, embed a CSRF
  token in the form, Tokens are available via `request.csrf_token()`
  can be provided through a hidden input and must be POST-ed named
  `csrf_token` e.g. in your form add:
      <input type="hidden" name="csrf_token" t-att-value="request.csrf_token()"/>

* if the form is generated or posted in javascript, the token value is
  available as `csrf_token` on `web.core` and as the `csrf_token`
  value in the default js-qweb execution context

* if the form is accessed by an external third party (e.g. REST API
  endpoint, payment gateway callback) you will need to disable CSRF
  protection (and implement your own protection if necessary) by
  passing the `csrf=False` parameter to the `route` decorator.
"#;

/// The Python `_logger = logging.getLogger('odoo.http')`.
fn logger() -> odoo::netsvc::Logger {
    odoo::netsvc::Logger::new("odoo.http")
}

// ---------------------------------------------------------------------------
// serialize_exception and conceal_debug_traceback
// ---------------------------------------------------------------------------

/// `serialize_exception(exception, message=None, arguments=None)`: the `data`
/// payload sent to RPC clients for an exception.
///
/// Deviation: Python embeds the full traceback in `debug`; the port has no
/// Python traceback to format, so `debug` always holds the exception-only line
/// (`"{Type}: {message}\n"`), which is exactly what Python produces for a
/// *concealed* exception (`with_traceback(None)`) — see the status file.
pub fn serialize_exception(
    exception: &OdooError,
    message: Option<&str>,
    arguments: Option<Value>,
) -> Object {
    let exception = without_traceback_if_concealed(exception);

    let (module, name) = exception_module_name(exception);

    let mut result = Object::new();
    result.insert("name".into(), Value::from(format!("{module}.{name}")));
    result.insert(
        "message".into(),
        // Python: `exception_to_unicode(exception) if message is None else message`
        Value::from(match message {
            Some(message) => message.to_string(),
            None => exception_to_unicode(exception),
        }),
    );
    result.insert(
        "arguments".into(),
        // Python: `exception.args if arguments is None else arguments` (a tuple)
        arguments.unwrap_or_else(|| Value::from_vec(exception.args())),
    );
    result.insert("timestamp".into(), Value::from(chrono::Utc::now().timestamp()));
    // Python: `getattr(exception, 'context', {})`
    result.insert("context".into(), Value::Object(exception.context()));
    result.insert("debug".into(), Value::from(format!("{name}: {exception}\n")));
    result
}

/// The `(module, class name)` of an exception as Python reports them
/// (`type(exception).__module__` / `.__name__`). The port's `OdooError` stands
/// for the exceptions of `odoo/exceptions.py`, the psycopg2 errors and the
/// Python builtins, so the module varies with the variant.
fn exception_module_name(exception: &OdooError) -> (&'static str, std::borrow::Cow<'static, str>) {
    match exception {
        OdooError::UserError(_)
        | OdooError::ValidationError(_)
        | OdooError::AccessError(_)
        | OdooError::AccessDenied(_)
        | OdooError::MissingError(_)
        | OdooError::LockError(_)
        | OdooError::RedirectWarning { .. }
        | OdooError::UnlinkBlockedError { .. }
        | OdooError::ConcurrencyError(_) => ("odoo.exceptions", exception.exception_type().into()),
        OdooError::Sql(sql_error) => ("psycopg2.errors", pascal_case(sql_error.kind.name()).into()),
        OdooError::CacheMiss(_) => ("builtins", "KeyError".into()),
        OdooError::Internal(_) => ("builtins", exception.exception_type().into()),
    }
}

/// `snake_case` → `PascalCase` (`unique_violation` → `UniqueViolation`, the
/// class names of `psycopg2.errors`).
fn pascal_case(name: &str) -> String {
    name.split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

/// `conceal_debug_traceback`: the `ContextDecorator` of dispatcher.py, ported
/// as a guard struct. Python's
/// `with conceal_debug_traceback(ValueError): body` becomes
/// `conceal_debug_traceback(&["ValueError"]).scope(body)`.
///
/// Conceal the traceback for the selected exceptions (or all exceptions
/// if none is specified) from the HTTP debug, while still logging it in
/// the server logs.
///
/// This utility works both as a decorator and as a context manager:
///
/// ```text
/// @route('/private/controller', auth='public')
/// @conceal_debug_traceback()
/// def private_controller(self):
///     ...
///
/// def private_util():
///     with conceal_debug_traceback(ValueError):
///         ...
/// ```
///
/// :param exceptions: The exception classes to conceal. All exceptions
///     by default missing.
pub struct ConcealDebugTraceback {
    /// The exception classes to conceal (`self.exceptions`); the port takes
    /// the type names (`exception_type()`), the only identity an `OdooError`
    /// exposes.
    exceptions: Vec<&'static str>,
}

impl ConcealDebugTraceback {
    /// `conceal_debug_traceback(*exceptions)`; an empty list means "all
    /// exceptions" (`exceptions or (Exception,)`).
    ///
    /// Deviation: Python rejects classes that are not `Exception` subclasses
    /// (`raise TypeError(f"{wrong_exc} is not an exception class.")`); the
    /// port takes type names and cannot type-check them.
    pub fn new(exceptions: &[&'static str]) -> ConcealDebugTraceback {
        let exceptions = if exceptions.is_empty() {
            // every exception: the port has no "Exception" root, keep the
            // empty list and match everything
            Vec::new()
        } else {
            exceptions.to_vec()
        };
        ConcealDebugTraceback { exceptions }
    }

    /// Whether the given error is one of the concealed exception classes
    /// (`__exit__`: `issubclass(exc_type, self.exceptions)`); an empty list
    /// conceals every exception.
    fn conceals(&self, error: &OdooError) -> bool {
        self.exceptions.is_empty() || self.exceptions.contains(&error.exception_type())
    }

    /// `__enter__`/`__exit__` around `body`.
    ///
    /// Deviation (dispatcher.py:130): on an error, Python sets
    /// `exc_value.conceal_debug_traceback = True` on the exception object as
    /// it propagates; the port's `OdooError` is a plain enum without such an
    /// attribute, so the flag cannot travel with the error — only the
    /// *built-in* concealment (`AccessDenied`) is seen by
    /// [`serialize_exception`]. The body runs and the error propagates
    /// unchanged; the missed concealment is logged. Giving the enum a conceal
    /// flag is an integrator decision (see the status file).
    pub async fn scope<F, Fut, T>(&self, body: F) -> OdooResult<T>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = OdooResult<T>>,
    {
        match body().await {
            Err(error) if self.conceals(&error) => {
                // Python: `exc_value.conceal_debug_traceback = True`
                log::debug!("conceal_debug_traceback: the traceback of {error} would be concealed from the HTTP debug (unrepresentable flag on OdooError)");
                Err(error)
            }
            other => other,
        }
    }

    /// `without_traceback_if_concealed(exception)`: return the exception
    /// stripped of its traceback when it is concealed.
    ///
    /// Python returns `copy.copy(exception).with_traceback(None)`, whose
    /// `traceback.format_exception` output is the exception-only line; the
    /// port's `debug` field is already the exception-only line (no traceback
    /// to strip), so the error is returned as is and the check only documents
    /// the concealed state.
    pub fn without_traceback_if_concealed<'e>(exception: &'e OdooError) -> &'e OdooError {
        // Python: `getattr(exception, 'conceal_debug_traceback', False)` — the
        // only errors carrying the flag are the `AccessDenied` (the class
        // attribute of exceptions.py) and the ones a `ConcealDebugTraceback`
        // marked, which the port cannot carry (see [`ConcealDebugTraceback`]).
        let _concealed = exception.conceal_debug_traceback();
        exception
    }
}

/// The `conceal_debug_traceback.without_traceback_if_concealed` call site of
/// `serialize_exception` (dispatcher.py:79).
fn without_traceback_if_concealed(exception: &OdooError) -> &OdooError {
    ConcealDebugTraceback::without_traceback_if_concealed(exception)
}

// ---------------------------------------------------------------------------
// The dispatcher registry (`_dispatchers`)
// ---------------------------------------------------------------------------

/// The constructor of a dispatcher (`_dispatchers[routing_type]` holds the
/// Python class, instantiated with the request; the port takes plain
/// constructors, the request is passed to every step).
pub type DispatcherConstructor = fn() -> std::sync::Arc<dyn Dispatcher>;

/// `_dispatchers`: the registry the Python fills through
/// `Dispatcher.__init_subclass__` for every subclass.
static _DISPATCHERS: [(&'static str, DispatcherConstructor); 3] = [
    ("http", new_http_dispatcher),
    ("jsonrpc", new_jsonrpc_dispatcher),
    ("json2", new_json2_dispatcher),
];

/// `dispatchers()`: the routing types and their dispatcher constructors (the
/// Python `_dispatchers` dict).
pub fn dispatchers() -> &'static [(&'static str, DispatcherConstructor)] {
    &_DISPATCHERS
}

/// `_dispatchers[routing_type](request)`: build the dispatcher serving the
/// given route type.
///
/// The Python `@route` decorator asserts the type is known at load time
/// (`@route(type=...) is not one of ...`), so an unknown type is unreachable
/// through the routing map.
pub fn dispatcher_for(routing_type: RouteType) -> std::sync::Arc<dyn Dispatcher> {
    let key = routing_type.routing_type();
    for (name, constructor) in dispatchers() {
        if *name == key {
            return constructor();
        }
    }
    unreachable!("no dispatcher registered for routing type {key}")
}

fn new_http_dispatcher() -> std::sync::Arc<dyn Dispatcher> {
    std::sync::Arc::new(HttpDispatcher)
}

fn new_jsonrpc_dispatcher() -> std::sync::Arc<dyn Dispatcher> {
    std::sync::Arc::new(JsonRPCDispatcher::new())
}

fn new_json2_dispatcher() -> std::sync::Arc<dyn Dispatcher> {
    std::sync::Arc::new(Json2Dispatcher::new())
}

// ---------------------------------------------------------------------------
// The session helpers of the default pre/post dispatch
// ---------------------------------------------------------------------------

/// The body of `Dispatcher.post_dispatch` between `save_session` and
/// `set_csp`: `response.headers.extend(self.request.future_response.headers)`
/// (dispatcher.py:214). Exposed for the integrator, who must call it *after*
/// `save_session` (a rotated session adds its cookie to `future_response`) and
/// before `root.set_csp` — see the trait's `post_dispatch` documentation.
pub fn extend_future_response_headers(response: &mut Response, req: &Request) {
    let future_headers = req.future_response().headers();
    // werkzeug `headers.extend(...)`: every header of the placeholder is
    // added, repeated names are appended.
    for (name, value) in future_headers.iter() {
        response.headers_mut().append(name, value.clone());
    }
}

// ---------------------------------------------------------------------------
// The endpoint call shared by the three dispatchers
// ---------------------------------------------------------------------------

/// The body shared by the three `dispatch` implementations after the params
/// are set (dispatcher.py:263-267, 370-374, 442-445):
///
/// ```python
/// if self.request.db:
///     result = self.request.registry['ir.http']._dispatch(endpoint)
/// else:
///     result = endpoint(**self.request.params)
/// ```
///
/// `ir.http._dispatch` (ir_http.py:477) is the captcha check through the
/// `ir.http` model of the base addon, then `endpoint(**request.params)`, then
/// the flattening of a QWeb response; no addon overrides it (see the status
/// file), so it is inlined here.
async fn call_endpoint(req: &Request, endpoint: &Route, with_db: bool) -> OdooResult<Response> {
    if with_db {
        // ir_http.py:477 `def _dispatch(cls, endpoint):`
        // Verify the captcha in case it was set on @http.route
        // https://httpwg.org/specs/rfc9110.html#safe.methods
        if let Some(captcha) = endpoint.routing.get("captcha").filter(|c| c.is_truthy()) {
            if !SAFE_HTTP_METHODS.contains(&req.method().as_str()) {
                req.env()?
                    .model("ir.http")
                    .call("_verify_request_recaptcha_token", &[captcha.clone()], &Object::new())
                    .await?;
            }
        }
    }
    let response = call_handler(req, endpoint).await?;
    if with_db && response.is_qweb() {
        // Python: `if isinstance(result, Response) and result.is_qweb:
        //     result.flatten()` (ir_http.py:484). `Response::flatten` is not
        // `Send` in the current http-core (it holds `&Response` across the
        // render await; `Response` is `!Sync` because of the streamed bodies),
        // so it cannot be awaited inside the Send-boxed dispatch future.
        todo!(
            "TODO(port): ir_http.py:485 uses Response.flatten (unit http-core: flatten/render \
             futures are not Send for the Send-boxed Dispatcher futures)"
        );
    }
    Ok(response)
}

/// `endpoint(**self.request.params)`: call the route's handler with the
/// request parameters. The Python `Endpoint` is the bound controller method;
/// the port calls the route's [`Handler`](crate::routing_map::Handler), whose
/// macro wraps the controller return value (`Response.load` for `type='http'`,
/// the json serialization for the json types — see the status file).
async fn call_handler(req: &Request, endpoint: &Route) -> OdooResult<Response> {
    let kwargs = req.params().unwrap_or_default();
    let args = RouteArgs { path: Object::new(), kwargs };
    (endpoint.handler)(req, args).await
}

/// The result value of a JSON-RPC / JSON-2 call. The Python `result =
/// endpoint(**params)` returns the raw value of the endpoint; the port's
/// `Handler` contract returns a `Response` for every route type, so a json
/// route serializes its return value through `make_json_response` and the
/// dispatcher reads the value back from the buffered body (see the status
/// file, Deviations).
fn response_result_value(response: &Response) -> OdooResult<Value> {
    match response.data() {
        Some(bytes) => {
            let text = std::str::from_utf8(bytes)
                .map_err(|e| OdooError::internal(format!("json route result is not UTF-8: {e}")))?;
            scriptsafe.loads(text)
        }
        None => Ok(null),
    }
}

// ---------------------------------------------------------------------------
// The werkzeug error page (`HTTPException.get_response`)
// ---------------------------------------------------------------------------

/// The status names of werkzeug's `HTTP_STATUS_CODES` for the statuses the
/// port emits; other statuses fall back on the `http` crate's canonical
/// reason.
fn http_status_name(status: u16) -> std::borrow::Cow<'static, str> {
    match status {
        400 => "Bad Request".into(),
        403 => "Forbidden".into(),
        404 => "Not Found".into(),
        409 => "Conflict".into(),
        422 => "Unprocessable Entity".into(),
        500 => "Internal Server Error".into(),
        _ => http::StatusCode::from_u16(status)
            .ok()
            .and_then(|code| code.canonical_reason())
            .unwrap_or("Unknown Error")
            .into(),
    }
}

/// `werkzeug.exceptions.HTTPException.get_response()`: the default error page
/// of werkzeug (`get_body`/`get_description`), which `HttpDispatcher
/// .handle_error` returns for the werkzeug exceptions (`return exc`) and
/// builds for the user errors
/// (`werkzeug_default_exceptions[exc.http_status](exc.args[0])`).
fn http_exception_response(status: u16, description: Option<&str>) -> Response {
    let name = http_status_name(status);
    // get_description: `escape(description).replace("\n", "<br>")`
    let description = html_escape(&Value::from(description.unwrap_or(""))).replace('\n', "<br>");
    let body = format!(
        "<!doctype html>\n<html lang=en>\n<title>{status} {name}</title>\n<h1>{name}</h1>\n<p>{description}</p>\n"
    );
    Response::with(body, status, HeaderMap::new())
}

// ---------------------------------------------------------------------------
// HttpDispatcher
// ---------------------------------------------------------------------------

/// `HttpDispatcher`: serves `type='http'` routes.
pub struct HttpDispatcher;

impl Dispatcher for HttpDispatcher {
    fn routing_type(&self) -> RouteType {
        RouteType::Http
    }

    fn mimetypes(&self) -> &'static [&'static str] {
        &["application/x-www-form-urlencoded", "multipart/form-data", "*/*"]
    }

    /// `is_compatible_with(request)`: `True`.
    fn is_compatible_with(&self, _req: &Request) -> bool {
        true
    }

    /// `dispatch(endpoint, args)`: perform http-related actions such as
    /// deserializing the request body and query-string and checking cors/csrf
    /// while dispatching a request to a ``type='http'`` route.
    ///
    /// See :meth:`~odoo.http.Response.load` method for the compatible
    /// endpoint return types.
    fn dispatch<'a>(&'a self, req: &'a Request, endpoint: &'a Route, args: RouteArgs) -> BoxedDispatch<'a, Response> {
        Box::pin(async move {
            // Python: `self.request.params = dict(self.request.get_http_params(), **args)`
            let mut params = req.get_http_params().await?;
            for (key, value) in args.path {
                params.insert(key, value);
            }
            req.set_params(params);

            // Check for CSRF token for relevant requests
            // Python: `is_http_method_safe = self.request.httprequest.method in SAFE_HTTP_METHODS`
            let is_http_method_safe = SAFE_HTTP_METHODS.contains(&req.method().as_str());
            // Python: `if not is_http_method_safe and endpoint.routing.get('csrf', True):`
            if !is_http_method_safe && endpoint.csrf.unwrap_or(true) {
                if req.db().is_none() {
                    // Python: `return self.request.redirect('/web/database/selector')`
                    return Ok(req.redirect("/web/database/selector", 303, true).await?);
                }

                // Python: `token = self.request.params.pop('csrf_token', None)`
                let mut params = req.params().unwrap_or_default();
                let token = params.shift_remove("csrf_token");
                req.set_params(params);
                // Python: `if not self.request.validate_csrf(token):`
                let token_str = token.as_ref().and_then(Value::as_str).unwrap_or("");
                if !req.validate_csrf(token_str).await? {
                    if token.is_some() {
                        // Python: `_logger.warning("CSRF validation failed on path '%s'", path)`
                        logger().warning(format!("CSRF validation failed on path '{}'", req.path()));
                    } else {
                        // Python: `_logger.warning(MISSING_CSRF_WARNING, path)`
                        logger().warning(format!(
                            "No CSRF validation token provided for path {:?}{}",
                            req.path(),
                            MISSING_CSRF_WARNING_BODY
                        ));
                    }
                    // Python: `raise BadRequest("Session expired (invalid CSRF token)")`
                    todo!(
                        "TODO(port): dispatcher.py:261 raises BadRequest('Session expired (invalid CSRF token)') \
                         — OdooError has no HTTP-400 variant (same gap as facade.abort, http-core)"
                    );
                }
            }

            call_endpoint(req, endpoint, req.db().is_some()).await
        })
    }

    /// `handle_error(exc)`: handle any exception that occurred while
    /// dispatching a request to a `type='http'` route. Also handle exceptions
    /// that occurred when no route matched the request path, when no fallback
    /// page could be delivered and that the request ``Content-Type`` was not
    /// json.
    ///
    /// :param Exception exc: the exception that occurred.
    /// :returns: a WSGI response
    fn handle_error<'a>(&'a self, req: &'a Request, error: OdooError) -> BoxedDispatch<'a, Response> {
        Box::pin(async move {
            // Python: `if isinstance(exc, SessionExpiredException):` — the port
            // recognizes the session-expiry errors through
            // `session::is_session_expired` (session.rs; the exception *type*
            // is mapped onto `AccessError` there, see its status file).
            if crate::session::is_session_expired(&error) {
                // Python: `if isinstance(exc, CheckIdentityException): return
                //     self.request.redirect_query('/web/session/identity', {...})`
                // — the port cannot tell `CheckIdentityException` apart from a
                // plain session expiry yet (same caveat in session.rs), so the
                // identity-confirmation redirect is not ported; the plain
                // branch below runs instead.
                let mut session = req.session();
                // Python: `was_connected = session.uid is not None`
                let was_connected = session.uid_opt().is_some();
                // Python: `logout(session, keep_db=True)`
                crate::session::logout(&mut session, true).await?;
                let mut query = Object::new();
                query.insert("redirect".into(), Value::from(req.full_path()));
                // Python: `response = self.request.redirect_query('/web/login',
                //     {'redirect': self.request.httprequest.full_path})`
                let mut response = req.redirect_query("/web/login", Some(&query), 303, true).await?;
                if was_connected {
                    // Python: `session_store().rotate(session, self.request.env)`
                    let env = req.env().ok();
                    crate::session::session_store().rotate(&mut session, env.as_ref(), false).await?;
                    // Python: `response.set_cookie('session_id', session.sid,
                    //     max_age=get_session_max_inactivity(self.request.env), httponly=True)`
                    let max_age = crate::session::get_session_max_inactivity(env.as_ref()).await?;
                    response
                        .set_cookie(
                            "session_id",
                            session.sid(),
                            Some(max_age),
                            CookieExpiration::Default,
                            Some("/"),
                            None,
                            false,
                            true,
                            None,
                            "required",
                        )
                        .await?;
                }
                // Python: the session object is shared with the request; the
                // port writes the mutated copy back.
                req.set_session(session);
                return Ok(response);
            }

            // Python: `if isinstance(exc, UserError):
            //     return werkzeug_default_exceptions[exc.http_status](exc.args[0])`
            // (the `except (KeyError, AttributeError)` fallback cannot happen:
            // the port's `http_status` is always a known werkzeug code)
            if error.is_user_error() {
                let args = error.args();
                let description = args.first().and_then(Value::as_str).unwrap_or("").to_string();
                return Ok(http_exception_response(error.http_status(), Some(&description)));
            }

            // Python: `if isinstance(exc, HTTPException): return exc` — the
            // port's `OdooError` is the HTTPException stand-in (facade.abort
            // maps the statuses onto it); the user-error family above already
            // renders its own status page. The remaining errors render as the
            // Python `return InternalServerError()` (an exception with no
            // description).
            Ok(http_exception_response(500, None))
        })
    }
}

// ---------------------------------------------------------------------------
// JsonRPCDispatcher
// ---------------------------------------------------------------------------

/// `JsonRPCDispatcher`: serves `type='jsonrpc'` (`'json'`) routes with the
/// JSON-RPC 2.0 envelope.
pub struct JsonRPCDispatcher {
    /// `self.jsonrequest` (the parsed body, set by `dispatch`).
    jsonrequest: Mutex<Value>,
    /// `self.request_id` (the `id` member of the payload, set by `dispatch`).
    request_id: Mutex<Value>,
}

impl JsonRPCDispatcher {
    /// `JsonRPCDispatcher(request)`: Python also takes the request it holds a
    /// weak reference to; the port passes the request to every step instead.
    pub fn new() -> JsonRPCDispatcher {
        JsonRPCDispatcher {
            jsonrequest: Mutex::new(Value::object()),
            request_id: Mutex::new(null),
        }
    }

    /// `_response(result=None, error=None)`: the JSON-RPC envelope around the
    /// result, or the error object.
    async fn _response(
        &self,
        req: &Request,
        result: Option<Value>,
        error: Option<Object>,
    ) -> OdooResult<Response> {
        let mut response = Object::new();
        response.insert("jsonrpc".into(), Value::from("2.0"));
        response.insert("id".into(), self.request_id.lock().expect("request_id lock").clone());
        match &error {
            Some(error) => {
                response.insert("error".into(), Value::Object(error.clone()));
            }
            None => {
                response.insert("result".into(), result.unwrap_or(null));
            }
        }

        let mut res = req
            .make_json_response(&Value::Object(response), HeaderMap::new(), None, 200)
            .await?;
        if let Some(error) = &error {
            // Python: `if timestamp := error.get('data', {}).get('timestamp'):
            //     res.headers['Date'] = format_date_time(timestamp)`
            if let Some(timestamp) = error
                .get("data")
                .and_then(|data| data.get("timestamp"))
                .filter(|timestamp| timestamp.is_truthy())
                .and_then(Value::to_i64)
            {
                // `format_date_time`: the RFC 1123 date of the timestamp
                let date = odoo_tools::send_file::http_date_from_timestamp(timestamp as f64);
                if let Ok(value) = HeaderValue::from_str(&date) {
                    res.headers_mut().insert(http::header::DATE, value);
                }
            }
        }
        Ok(res)
    }
}

impl Dispatcher for JsonRPCDispatcher {
    fn routing_type(&self) -> RouteType {
        RouteType::JsonRpc
    }

    fn mimetypes(&self) -> &'static [&'static str] {
        &["application/json", "application/json-rpc"]
    }

    /// `is_compatible_with(request)`: `request.httprequest.mimetype in cls.mimetypes`.
    fn is_compatible_with(&self, req: &Request) -> bool {
        let mimetype = req.httprequest().mimetype();
        self.mimetypes().contains(&mimetype.as_str())
    }

    /// `dispatch(endpoint, args)`: JSON-RPC 2 over HTTP.
    ///
    /// Our implementation differs from the specification on two points:
    ///
    /// 1. The ``method`` member of the JSON-RPC request payload is
    ///    ignored as the HTTP path is already used to route the request
    ///    to the controller.
    /// 2. We only support parameter structures by-name, i.e. the
    ///    ``params`` member of the JSON-RPC request payload MUST be a
    ///    JSON Object and not a JSON Array.
    ///
    /// In addition, it is possible to pass a context that replaces
    /// the session context via a special ``context`` argument that is
    /// removed prior to calling the endpoint.
    ///
    /// Successful request::
    ///
    ///   --> {"jsonrpc": "2.0", "method": "call", "params": {"arg1": "val1" }, "id": null}
    ///
    ///   <-- {"jsonrpc": "2.0", "result": { "res1": "val1" }, "id": null}
    ///
    /// Request producing a error::
    ///
    ///   --> {"jsonrpc": "2.0", "method": "call", "params": {"arg1": "val1" }, "id": null}
    ///
    ///   <-- {"jsonrpc": "2.0", "error": {"code": 1, "message": "End user error message.", "data": {"code": "codestring", "debug": "traceback" } }, "id": null}
    fn dispatch<'a>(&'a self, req: &'a Request, endpoint: &'a Route, args: RouteArgs) -> BoxedDispatch<'a, Response> {
        Box::pin(async move {
            // Python:
            //   try:
            //       self.jsonrequest = self.request.get_json_data()
            //       self.request_id = self.jsonrequest.get('id')
            //   except ValueError:
            //       abort(Response("Invalid JSON data", status=400))
            //   except AttributeError:
            //       abort(Response("Invalid JSON-RPC data", status=400))
            let jsonrequest = match req.get_json_data() {
                Ok(jsonrequest) => jsonrequest,
                Err(_) => todo!(
                    "TODO(port): dispatcher.py:363 aborts with Response('Invalid JSON data', status=400) \
                     to bypass handle_error (the port has no abort-with-Response channel)"
                ),
            };
            let request_id = jsonrequest.get("id").cloned().unwrap_or(null);
            if !matches!(jsonrequest, Value::Object(_)) {
                todo!(
                    "TODO(port): dispatcher.py:366 aborts with Response('Invalid JSON-RPC data', status=400) \
                     (the JSON-RPC payload must be an object)"
                );
            }
            *self.jsonrequest.lock().expect("jsonrequest lock") = jsonrequest.clone();
            *self.request_id.lock().expect("request_id lock") = request_id;

            // Python: `self.request.params = dict(self.jsonrequest.get('params', {}), **args)`
            let mut params = match jsonrequest.get("params") {
                Some(Value::Object(params)) => params.clone(),
                Some(other) => {
                    // Python: `dict(<not a dict>, **args)` raises TypeError
                    return Err(OdooError::internal(format!(
                        "dict() argument must be a dict, not {}",
                        other.type_name()
                    )));
                }
                None => Object::new(),
            };
            for (key, value) in args.path {
                params.insert(key, value);
            }
            req.set_params(params);

            let result = call_endpoint(req, endpoint, req.db().is_some()).await?;

            // Python: `return self._response(result)` — the result value is
            // read back from the handler's json response (see
            // [`response_result_value`]).
            let result = response_result_value(&result)?;
            self._response(req, Some(result), None).await
        })
    }

    /// `handle_error(exc)`: handle any exception that occurred while
    /// dispatching a request to a `type='jsonrpc'` route. Also handle
    /// exceptions that occurred when no route matched the request path, that
    /// no fallback page could be delivered and that the request
    /// ``Content-Type`` was json.
    ///
    /// :param exc: the exception that occurred.
    /// :returns: a WSGI application
    fn handle_error<'a>(&'a self, req: &'a Request, error: OdooError) -> BoxedDispatch<'a, Response> {
        Box::pin(async move {
            // Python:
            //   error = {
            //       'code': 0,  # we don't care of this code
            //       'message': "Odoo Server Error",
            //       'data': serialize_exception(exc),
            //   }
            let mut error_data = Object::new();
            error_data.insert("code".into(), Value::from(0)); // we don't care of this code
            error_data.insert("message".into(), Value::from("Odoo Server Error"));
            error_data.insert("data".into(), Value::Object(serialize_exception(&error, None, None)));

            if matches!(error, OdooError::MissingError(_)) {
                // Python: `if isinstance(exc, NotFound):`
                error_data.insert("code".into(), Value::from(404));
                error_data.insert("message".into(), Value::from("404: Not Found"));
            } else if crate::session::is_session_expired(&error) {
                // Python: `elif isinstance(exc, SessionExpiredException):` —
                // the port recognizes the session-expiry errors through
                // `session::is_session_expired` (session.rs).
                error_data.insert("code".into(), Value::from(100));
                error_data.insert("message".into(), Value::from("Odoo Session Expired"));
            }

            self._response(req, None, Some(error_data)).await
        })
    }
}

// ---------------------------------------------------------------------------
// Json2Dispatcher
// ---------------------------------------------------------------------------

/// `Json2Dispatcher`: serves `type='json2'` routes, a plain JSON body in, a
/// plain JSON body out.
pub struct Json2Dispatcher {
    /// `self.jsonrequest` (the parsed body, set by `dispatch`).
    jsonrequest: Mutex<Value>,
}

impl Json2Dispatcher {
    /// `Json2Dispatcher(request)`: Python also takes the request it holds a
    /// weak reference to; the port passes the request to every step instead.
    pub fn new() -> Json2Dispatcher {
        Json2Dispatcher { jsonrequest: Mutex::new(null) }
    }
}

impl Dispatcher for Json2Dispatcher {
    fn routing_type(&self) -> RouteType {
        RouteType::Json2
    }

    fn mimetypes(&self) -> &'static [&'static str] {
        &["application/json"]
    }

    /// `is_compatible_with(request)`: a json mimetype, or no body at all.
    fn is_compatible_with(&self, req: &Request) -> bool {
        let mimetype = req.httprequest().mimetype();
        // Python: `request.httprequest.mimetype in cls.mimetypes
        //     or not request.httprequest.content_length`
        self.mimetypes().contains(&mimetype.as_str())
            || !req.httprequest().content_length().is_some_and(|length| length != 0)
    }

    /// `dispatch(endpoint, args)`: the body of the request is the parameters
    /// object; the endpoint's return value is sent back as the JSON body.
    fn dispatch<'a>(&'a self, req: &'a Request, endpoint: &'a Route, args: RouteArgs) -> BoxedDispatch<'a, Response> {
        Box::pin(async move {
            // "args" are the path parameters, "id" in /web/image/<id>
            if req.httprequest().content_length().is_some_and(|length| length != 0) {
                match req.get_json_data() {
                    Ok(jsonrequest) => *self.jsonrequest.lock().expect("jsonrequest lock") = jsonrequest,
                    Err(e) => {
                        // Python: `raise BadRequest(f"could not parse the body as json: {exc.args[0]}")`
                        todo!(
                            "TODO(port): dispatcher.py:436 raises BadRequest('could not parse the body as json: ...') \
                             — OdooError has no HTTP-400 variant (same gap as facade.abort, http-core); parse error: {e}"
                        );
                    }
                }
            }
            // Python:
            //   try:
            //       self.request.params = self.jsonrequest | args
            //   except TypeError:
            //       self.request.params = dict(args)  # make a copy
            let jsonrequest = self.jsonrequest.lock().expect("jsonrequest lock").clone();
            let params = match &jsonrequest {
                Value::Object(jsonrequest) => {
                    // `jsonrequest | args`: the path arguments win
                    let mut params = jsonrequest.clone();
                    for (key, value) in args.path {
                        params.insert(key, value);
                    }
                    params
                }
                _ => args.path, // make a copy
            };
            req.set_params(params);

            let result = call_endpoint(req, endpoint, req.db().is_some()).await?;

            // Python:
            //   if isinstance(result, Response):
            //       return result
            //   return self.request.make_json_response(result)
            // In the port the `Handler` contract always returns a Response:
            // json-route handlers serialize their own return value, so the
            // response is returned as is (see the status file).
            Ok(result)
        })
    }

    /// `handle_error(exc)`: the error serialized as a plain JSON body.
    fn handle_error<'a>(&'a self, req: &'a Request, error: OdooError) -> BoxedDispatch<'a, Response> {
        Box::pin(async move {
            // Python: `if isinstance(exc, HTTPException) and exc.response: return exc.response`
            // — the port's `OdooError` carries no `response` attribute (set by
            // serve_nodb for the nodb 404 page); a custom response cannot
            // travel with the error, see the status file.

            // Python: `headers = None` — and, in the HTTPException branch, the
            // exception's headers minus their Content-Type; the port's
            // `OdooError` carries no headers.
            let headers = HeaderMap::new();

            let status;
            let body;
            if error.is_user_error() || crate::session::is_session_expired(&error) {
                // Python: `isinstance(exc, (UserError, SessionExpiredException))` —
                // the port recognizes the session-expiry errors through
                // `session::is_session_expired` (session.rs), whose HTTP
                // status is 403, like Python's.
                status = error.http_status();
                body = serialize_exception(&error, None, None);
            } else {
                // Python: `elif isinstance(exc, HTTPException)` (with
                // `message=exc.description, arguments=(exc.description, exc.code)`)
                // and `else: status = HTTPStatus.INTERNAL_SERVER_ERROR` — the
                // port's non-user errors are all of the second kind: an
                // InternalServerError.
                status = 500;
                body = serialize_exception(&error, None, None);
            }

            req.make_json_response(&Value::Object(body), headers, None, status).await
        })
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::routing_map::BoxedHandler;

    fn request_for(method: &str, uri: &str, headers: &[(&str, &str)], body: &str) -> Request {
        let mut builder = http::Request::builder().method(method).uri(uri);
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        Request::from_http(builder.body(bytes::Bytes::from(body.to_string())).unwrap(), None)
    }

    fn route_for(type_: RouteType, csrf: Option<bool>, save_session: Option<bool>, cors: Option<&'static str>) -> Route {
        Route {
            path: "/x",
            methods: &["GET"],
            type_,
            auth: Default::default(),
            csrf,
            readonly: crate::routing_map::Readonly::Fixed(false),
            save_session,
            cors,
            routing: Object::new().into(),
            handler: echo_params_handler(),
        }
    }

    /// A handler answering with the JSON of the request params, for the
    /// dispatch tests.
    fn echo_params_handler() -> crate::routing_map::Handler {
        Arc::new(|req: &Request, _args: RouteArgs| -> BoxedHandler<'_> {
            let params = req.params().unwrap_or_default();
            Box::pin(async move {
                let value = Value::Object(params);
                req.make_json_response(&value, HeaderMap::new(), None, 200).await
            })
        })
    }

    /// `serialize_exception`: the shape of the `data` payload.
    #[test]
    fn test_serialize_exception_shape() {
        let data = serialize_exception(&OdooError::user("error message"), None, None);
        assert_eq!(data.get("name"), Some(&Value::from("odoo.exceptions.UserError")));
        assert_eq!(data.get("message"), Some(&Value::from("error message")));
        assert_eq!(
            data.get("arguments"),
            Some(&Value::from_vec(vec![Value::from("error message")]))
        );
        assert_eq!(data.get("context"), Some(&Value::object()));
        // the debug line is the exception-only shape (`Type: message\n`)
        assert_eq!(data.get("debug"), Some(&Value::from("UserError: error message\n")));
        // the timestamp is the current unix time (seconds)
        let timestamp = data.get("timestamp").unwrap().to_i64().unwrap();
        assert!((chrono::Utc::now().timestamp() - timestamp).abs() < 5);
    }

    /// `serialize_exception`: the module/name of the error families, the
    /// `message`/`arguments` overrides and the concealment.
    #[test]
    fn test_serialize_exception_names_and_overrides() {
        let data = serialize_exception(&OdooError::missing("gone"), None, None);
        assert_eq!(data.get("name"), Some(&Value::from("odoo.exceptions.MissingError")));
        let data = serialize_exception(&OdooError::access_denied(), None, None);
        assert_eq!(data.get("name"), Some(&Value::from("odoo.exceptions.AccessDenied")));
        let data = serialize_exception(&OdooError::internal("boom"), None, None);
        assert_eq!(data.get("name"), Some(&Value::from("builtins.RuntimeError")));
        let data = serialize_exception(
            &OdooError::Sql(SqlError {
                message: "duplicate key".into(),
                code: "23505".into(),
                kind: odoo::SqlErrorKind::UniqueViolation,
                constraint_name: None,
                table_name: None,
                column_name: None,
                detail: None,
                hint: None,
            }),
            None,
            None,
        );
        assert_eq!(data.get("name"), Some(&Value::from("psycopg2.errors.UniqueViolation")));

        let data = serialize_exception(
            &OdooError::user("inner"),
            Some("outer"),
            Some(v!((1, 2))),
        );
        assert_eq!(data.get("message"), Some(&Value::from("outer")));
        assert_eq!(data.get("arguments"), Some(&v!((1, 2))));
    }

    /// The `AccessDenied` class attribute conceals the debug (`conceal_debug_traceback = True`,
    /// exceptions.py:51); the other errors keep theirs.
    #[test]
    fn test_serialize_exception_conceal() {
        // Python: `copy.copy(exception).with_traceback(None)` formats as the
        // exception-only line — the port's debug is always that shape, and
        // `without_traceback_if_concealed` returns the error unchanged.
        let denied = OdooError::access_denied();
        assert!(denied.conceal_debug_traceback());
        let same = without_traceback_if_concealed(&denied);
        assert!(matches!(same, OdooError::AccessDenied(_)));
        let data = serialize_exception(&denied, None, None);
        assert_eq!(data.get("debug"), Some(&Value::from("AccessDenied: Access Denied\n")));
        assert!(!data.get("debug").unwrap().as_str().unwrap().contains("Traceback"));

        let user = OdooError::user("nope");
        assert!(!user.conceal_debug_traceback());
        assert!(std::ptr::eq(without_traceback_if_concealed(&user), &user));
    }

    /// `conceal_debug_traceback.scope`: the body runs and the error
    /// propagates (the concealment flag cannot be attached to the error, see
    /// the status file).
    #[tokio::test]
    async fn test_conceal_debug_traceback_scope() {
        let guard = ConcealDebugTraceback::new(&["ValueError"]);
        let result: OdooResult<i64> = guard.scope(|| async { Ok(42) }).await;
        assert_eq!(result.unwrap(), 42);
        let result: OdooResult<i64> = guard.scope(|| async { Err(OdooError::internal("ValueError-like")) }).await;
        assert!(result.is_err());
    }

    /// The dispatcher registry: one constructor per routing type, matching the
    /// Python `_dispatchers` keys.
    #[test]
    fn test_dispatchers_registry() {
        let names: Vec<&str> = dispatchers().iter().map(|(name, _)| *name).collect();
        assert_eq!(names, vec!["http", "jsonrpc", "json2"]);
        assert_eq!(dispatcher_for(RouteType::Http).routing_type(), RouteType::Http);
        assert_eq!(dispatcher_for(RouteType::JsonRpc).routing_type(), RouteType::JsonRpc);
        assert_eq!(dispatcher_for(RouteType::Json2).routing_type(), RouteType::Json2);
    }

    /// `is_compatible_with` for the three dispatchers.
    #[test]
    fn test_is_compatible_with() {
        let http = HttpDispatcher;
        let jsonrpc = JsonRPCDispatcher::new();
        let json2 = Json2Dispatcher::new();

        let request = request_for("POST", "/x", &[("Content-Type", "application/json")], "{}");
        assert!(http.is_compatible_with(&request)); // */* accepts everything
        assert!(jsonrpc.is_compatible_with(&request));
        assert!(json2.is_compatible_with(&request));

        let request =
            request_for("POST", "/x", &[("Content-Type", "application/json-rpc"), ("Content-Length", "2")], "{}");
        assert!(http.is_compatible_with(&request));
        assert!(jsonrpc.is_compatible_with(&request));
        assert!(!json2.is_compatible_with(&request));

        let request =
            request_for("POST", "/x", &[("Content-Type", "text/html"), ("Content-Length", "4")], "body");
        assert!(http.is_compatible_with(&request));
        assert!(!jsonrpc.is_compatible_with(&request));
        // Json2 also accepts requests without a body (no Content-Length at all)
        assert!(!json2.is_compatible_with(&request));
        let request = request_for("GET", "/x", &[("Content-Type", "text/html")], "");
        assert!(json2.is_compatible_with(&request));
        // content_length 0 is falsy (`not content_length`)
        let request =
            request_for("POST", "/x", &[("Content-Type", "text/html"), ("Content-Length", "0")], "");
        assert!(json2.is_compatible_with(&request));
    }

    /// The default `pre_dispatch`: `session.can_save &= routing.get('save_session', True)`.
    #[tokio::test]
    async fn test_pre_dispatch_save_session() {
        let dispatcher = HttpDispatcher;
        let request = request_for("GET", "/x", &[], "");

        // no `save_session` in the routing: `can_save` stays true
        let route = route_for(RouteType::Http, None, None, None);
        dispatcher.pre_dispatch(&request, &route, &RouteArgs::default()).await.unwrap();
        assert!(request.session().can_save());

        // `save_session=False` (e.g. auth='bearer'): `can_save` turns false
        let route = route_for(RouteType::Http, None, Some(false), None);
        dispatcher.pre_dispatch(&request, &route, &RouteArgs::default()).await.unwrap();
        assert!(!request.session().can_save());

        // `&=`: a false flag never goes back up
        let route = route_for(RouteType::Http, None, Some(true), None);
        dispatcher.pre_dispatch(&request, &route, &RouteArgs::default()).await.unwrap();
        assert!(!request.session().can_save());
    }

    /// The default `pre_dispatch`: `max_content_length` in the routing lowers
    /// the request limit.
    #[tokio::test]
    async fn test_pre_dispatch_max_content_length() {
        let dispatcher = HttpDispatcher;
        let request = request_for("GET", "/x", &[], "");
        assert_eq!(request.max_content_length(), crate::facade::DEFAULT_MAX_CONTENT_LENGTH);

        let mut route = route_for(RouteType::Http, None, None, None);
        route.routing.insert("max_content_length".into(), Value::from(1024));
        dispatcher.pre_dispatch(&request, &route, &RouteArgs::default()).await.unwrap();
        assert_eq!(request.max_content_length(), 1024);
    }

    /// `HttpDispatcher.dispatch`: the params are `get_http_params() ** args`
    /// and the handler receives them (no database: the CSRF check redirects).
    #[tokio::test]
    async fn test_http_dispatch_params() {
        let dispatcher = HttpDispatcher;
        let request = request_for("GET", "/x?a=1", &[], "");
        let mut args = RouteArgs::default();
        args.path.insert("id".into(), Value::from(7));
        args.path.insert("a".into(), Value::from("from-path"));

        let route = route_for(RouteType::Http, None, None, None);
        let response = dispatcher.dispatch(&request, &route, args).await.unwrap();
        let body = response.data().unwrap();
        let params: Object =
            scriptsafe.loads(std::str::from_utf8(body).unwrap()).unwrap().as_object().cloned().unwrap();
        // the query string, overridden by the path arguments
        assert_eq!(params.get("a"), Some(&Value::from("from-path")));
        assert_eq!(params.get("id"), Some(&Value::from(7)));
    }

    /// `HttpDispatcher.dispatch`: a safe method with csrf does not redirect;
    /// an unsafe method without a database redirects to the database selector.
    #[tokio::test]
    async fn test_http_dispatch_csrf_without_db() {
        let dispatcher = HttpDispatcher;
        let request = request_for("GET", "/x", &[], "");
        let route = route_for(RouteType::Http, Some(true), None, None);
        // GET is safe: no csrf check, the handler runs
        let response = dispatcher.dispatch(&request, &route, RouteArgs::default()).await.unwrap();
        assert_eq!(response.status(), 200);

        // POST is unsafe: no database -> redirect to the selector
        let request = request_for("POST", "/x", &[], "");
        let response = dispatcher.dispatch(&request, &route, RouteArgs::default()).await.unwrap();
        assert_eq!(response.status(), 303);
        let location = response.headers().get(http::header::LOCATION).unwrap().to_str().unwrap();
        assert_eq!(location, "/web/database/selector");

        // csrf=False routes skip the check
        let route = route_for(RouteType::Http, Some(false), None, None);
        let request = request_for("POST", "/x", &[], "");
        let response = dispatcher.dispatch(&request, &route, RouteArgs::default()).await.unwrap();
        assert_eq!(response.status(), 200);
    }

    /// `HttpDispatcher.handle_error`: the werkzeug error pages.
    #[tokio::test]
    async fn test_http_handle_error() {
        let dispatcher = HttpDispatcher;
        let request = request_for("GET", "/x", &[], "");

        // a user error renders the page of its status with its message
        let response = dispatcher.handle_error(&request, OdooError::user("bad input")).await.unwrap();
        assert_eq!(response.status(), 422);
        let body = std::str::from_utf8(response.data().unwrap()).unwrap();
        assert!(body.contains("<title>422 Unprocessable Entity</title>"), "{body}");
        assert!(body.contains("<p>bad input</p>"), "{body}");

        let response = dispatcher.handle_error(&request, OdooError::missing("no such thing")).await.unwrap();
        assert_eq!(response.status(), 404);
        let body = std::str::from_utf8(response.data().unwrap()).unwrap();
        assert!(body.contains("<title>404 Not Found</title>"), "{body}");
        assert!(body.contains("<p>no such thing</p>"), "{body}");

        // anything else is an InternalServerError
        let response = dispatcher.handle_error(&request, OdooError::internal("boom")).await.unwrap();
        assert_eq!(response.status(), 500);
        let body = std::str::from_utf8(response.data().unwrap()).unwrap();
        assert!(body.contains("<title>500 Internal Server Error</title>"), "{body}");
        assert!(body.contains("<h1>Internal Server Error</h1>"), "{body}");
    }

    /// `JsonRPCDispatcher._response`: the two envelopes of the `dispatch`
    /// docstring.
    #[tokio::test]
    async fn test_jsonrpc_response_envelopes() {
        let dispatcher = JsonRPCDispatcher::new();
        let request = request_for("POST", "/x", &[("Content-Type", "application/json")], "{}");
        *dispatcher.request_id.lock().unwrap() = null;

        // Successful request:
        //   <-- {"jsonrpc": "2.0", "result": { "res1": "val1" }, "id": null}
        let result = v!({"res1": "val1"});
        let response = dispatcher._response(&request, Some(result), None).await.unwrap();
        assert_eq!(response.status(), 200);
        let body = std::str::from_utf8(response.data().unwrap()).unwrap();
        assert_eq!(body, r#"{"jsonrpc": "2.0", "id": null, "result": {"res1": "val1"}}"#);
        let content_type = response.headers().get(http::header::CONTENT_TYPE).unwrap().to_str().unwrap();
        assert_eq!(content_type, "application/json; charset=utf-8");

        // Request producing a error:
        //   <-- {"jsonrpc": "2.0", "error": {"code": 1, "message": "...", "data": {...}}, "id": null}
        let mut error = Object::new();
        error.insert("code".into(), Value::from(1));
        error.insert("message".into(), Value::from("End user error message."));
        let mut data = Object::new();
        data.insert("code".into(), Value::from("codestring"));
        error.insert("data".into(), Value::Object(data));
        let response = dispatcher._response(&request, None, Some(error)).await.unwrap();
        let body = std::str::from_utf8(response.data().unwrap()).unwrap();
        assert_eq!(
            body,
            r#"{"jsonrpc": "2.0", "id": null, "error": {"code": 1, "message": "End user error message.", "data": {"code": "codestring"}}}"#
        );
        // no timestamp in the data: no Date header
        assert!(response.headers().get(http::header::DATE).is_none());
    }

    /// `JsonRPCDispatcher._response`: the `Date` header from `data.timestamp`.
    #[tokio::test]
    async fn test_jsonrpc_response_date_header() {
        let dispatcher = JsonRPCDispatcher::new();
        let request = request_for("POST", "/x", &[("Content-Type", "application/json")], "{}");
        *dispatcher.request_id.lock().unwrap() = Value::from(7);

        let mut error = Object::new();
        let mut data = Object::new();
        data.insert("timestamp".into(), Value::from(1_600_000_000));
        error.insert("data".into(), Value::Object(data));
        let response = dispatcher._response(&request, None, Some(error)).await.unwrap();
        let body = std::str::from_utf8(response.data().unwrap()).unwrap();
        // the request id travels in the envelope
        assert!(body.contains(r#""id": 7"#), "{body}");
        // Python: `res.headers['Date'] = format_date_time(timestamp)`
        let date = response.headers().get(http::header::DATE).unwrap().to_str().unwrap();
        assert_eq!(date, "Sun, 13 Sep 2020 12:26:40 GMT");
    }

    /// `JsonRPCDispatcher.dispatch`: the payload parsing, the params merge and
    /// the result envelope.
    #[tokio::test]
    async fn test_jsonrpc_dispatch() {
        let dispatcher = JsonRPCDispatcher::new();
        let request = request_for(
            "POST",
            "/x",
            &[("Content-Type", "application/json")],
            r#"{"jsonrpc": "2.0", "method": "call", "params": {"arg1": "val1"}, "id": null}"#,
        );
        let mut args = RouteArgs::default();
        args.path.insert("id".into(), Value::from(42));

        let route = route_for(RouteType::JsonRpc, None, None, None);
        let response = dispatcher.dispatch(&request, &route, args).await.unwrap();
        let body = std::str::from_utf8(response.data().unwrap()).unwrap();
        // the handler echoed the params: `{"arg1": "val1", "id": 42}` — the
        // path arguments are merged over the payload params
        assert_eq!(
            body,
            r#"{"jsonrpc": "2.0", "id": null, "result": {"arg1": "val1", "id": 42}}"#
        );
        // the request_id is stored on the dispatcher (`self.jsonrequest.get('id')`)
        assert_eq!(*dispatcher.request_id.lock().unwrap(), null);
    }

    /// `JsonRPCDispatcher.handle_error`: the error envelope.
    #[tokio::test]
    async fn test_jsonrpc_handle_error() {
        let dispatcher = JsonRPCDispatcher::new();
        let request = request_for("POST", "/x", &[("Content-Type", "application/json")], "{}");

        // Python: `isinstance(exc, NotFound): code = 404, message = "404: Not Found"`
        let response = dispatcher.handle_error(&request, OdooError::missing("nope")).await.unwrap();
        let body = std::str::from_utf8(response.data().unwrap()).unwrap();
        let envelope: Object = scriptsafe.loads(body).unwrap().as_object().cloned().unwrap();
        assert_eq!(envelope.get("jsonrpc"), Some(&Value::from("2.0")));
        let error = envelope.get("error").unwrap().as_object().unwrap();
        assert_eq!(error.get("code"), Some(&Value::from(404)));
        assert_eq!(error.get("message"), Some(&Value::from("404: Not Found")));
        let data = error.get("data").unwrap().as_object().unwrap();
        assert_eq!(data.get("name"), Some(&Value::from("odoo.exceptions.MissingError")));
        assert_eq!(data.get("debug"), Some(&Value::from("MissingError: nope\n")));

        // any other error: code 0, "Odoo Server Error"
        let response = dispatcher.handle_error(&request, OdooError::internal("boom")).await.unwrap();
        let body = std::str::from_utf8(response.data().unwrap()).unwrap();
        let envelope: Object = scriptsafe.loads(body).unwrap().as_object().cloned().unwrap();
        let error = envelope.get("error").unwrap().as_object().unwrap();
        assert_eq!(error.get("code"), Some(&Value::from(0)));
        assert_eq!(error.get("message"), Some(&Value::from("Odoo Server Error")));
    }

    /// `Json2Dispatcher.dispatch`: the body is the params object; a Response
    /// return is passed through.
    #[tokio::test]
    async fn test_json2_dispatch() {
        let dispatcher = Json2Dispatcher::new();
        let request = request_for(
            "POST",
            "/web/image/42",
            &[("Content-Type", "application/json"), ("Content-Length", "14")],
            r#"{"width": 100}"#,
        );
        let mut args = RouteArgs::default();
        args.path.insert("id".into(), Value::from(42));

        let route = route_for(RouteType::Json2, None, None, None);
        let response = dispatcher.dispatch(&request, &route, args).await.unwrap();
        let body = std::str::from_utf8(response.data().unwrap()).unwrap();
        // the handler echoed the params: the body object with the path
        // argument (`self.jsonrequest | args`)
        let params: Object = scriptsafe.loads(body).unwrap().as_object().cloned().unwrap();
        assert_eq!(params.get("width"), Some(&Value::from(100)));
        assert_eq!(params.get("id"), Some(&Value::from(42)));

        // no body: `self.jsonrequest | args` falls back on `dict(args)`
        let dispatcher = Json2Dispatcher::new();
        let request = request_for("GET", "/web/image/7", &[], "");
        let mut args = RouteArgs::default();
        args.path.insert("id".into(), Value::from(7));
        let response = dispatcher.dispatch(&request, &route, args).await.unwrap();
        let body = std::str::from_utf8(response.data().unwrap()).unwrap();
        let params: Object = scriptsafe.loads(body).unwrap().as_object().cloned().unwrap();
        assert_eq!(params.get("id"), Some(&Value::from(7)));
    }

    /// `Json2Dispatcher.handle_error`: the error serialized as a JSON body.
    #[tokio::test]
    async fn test_json2_handle_error() {
        let dispatcher = Json2Dispatcher::new();
        let request = request_for("POST", "/x", &[("Content-Type", "application/json")], "{}");

        // Python: `isinstance(exc, (UserError, SessionExpiredException)):
        //     status = exc.http_status; body = serialize_exception(exc)`
        let response = dispatcher.handle_error(&request, OdooError::user("nope")).await.unwrap();
        assert_eq!(response.status(), 422);
        let body = std::str::from_utf8(response.data().unwrap()).unwrap();
        let data: Object = scriptsafe.loads(body).unwrap().as_object().cloned().unwrap();
        assert_eq!(data.get("name"), Some(&Value::from("odoo.exceptions.UserError")));
        assert_eq!(data.get("message"), Some(&Value::from("nope")));

        // Python: `else: status = HTTPStatus.INTERNAL_SERVER_ERROR`
        let response = dispatcher.handle_error(&request, OdooError::internal("boom")).await.unwrap();
        assert_eq!(response.status(), 500);
        let body = std::str::from_utf8(response.data().unwrap()).unwrap();
        let data: Object = scriptsafe.loads(body).unwrap().as_object().cloned().unwrap();
        assert_eq!(data.get("name"), Some(&Value::from("builtins.RuntimeError")));
    }

    /// `extend_future_response_headers`: the future response headers are
    /// appended to the response (`post_dispatch`'s merge step).
    #[tokio::test]
    async fn test_extend_future_response_headers() {
        let request = request_for("GET", "/x", &[], "");
        request
            .future_response()
            .set_cookie(
                "session_id",
                "abc",
                None,
                crate::response::CookieExpiration::Session,
                Some("/"),
                None,
                false,
                true,
                None,
                "required",
            )
            .await
            .unwrap();
        let mut response = Response::new("body");
        extend_future_response_headers(&mut response, &request);
        let set_cookies: Vec<_> = response
            .headers()
            .get_all(http::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect();
        assert_eq!(set_cookies.len(), 1);
        assert!(set_cookies[0].starts_with("session_id=abc;"), "{}", set_cookies[0]);
    }
}
