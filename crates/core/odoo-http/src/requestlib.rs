//! Port of `odoo/http/requestlib.py` (unit: http-core).
//!
//! `Request` wraps the incoming HTTP request with the request parameters, the
//! session utilities and the dispatching state (docs/HTTP_DESIGN.md §2). It
//! is `Arc<RequestInner>`: a cheap handle with interior mutability, because
//! the router fills it in while it is already handed around (`db`,
//! `registry`, `env`, `session`, the dispatcher, the matched route).
//!
//! The free functions `borrow_request`, `fragment_to_query_string` and
//! `is_cors_preflight` are ported too, as well as the pieces of werkzeug the
//! Python file leans on (the `Accept-Language` parsing of
//! `accept_languages.best`, the babel `parse_locale`/`LOCALE_ALIASES` pair,
//! the cookie parsing and the `url_encode` helper), which have no equivalent
//! in the vendored dependencies.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

use bytes::Bytes;
use chrono::Utc;
use hmac::Mac;
use http::header::{CONTENT_LENGTH, CONTENT_TYPE, LOCATION};
use http::{HeaderMap, HeaderValue, Method};
use once_cell::sync::Lazy;
use regex::Regex;
use sha1::Sha1;

use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_orm::environments::Environment;
use odoo_orm::method::Ret;
use odoo_orm::records::IntoContext;
use odoo_orm::registry::Registry;
use odoo_tools::api_key::is_readonly_api_key;
use odoo_tools::json::scriptsafe;

use crate::dispatcher::Dispatcher;
use crate::response::{CookieExpiration, FutureResponse, Response, ResponseBody};
use crate::root;
use crate::routing_map::{Route, RouteArgs};
use crate::session::Session;

/// `DEFAULT_MAX_CONTENT_LENGTH` / `MAX_FORM_SIZE` are imported from
/// `_facade` (requestlib.py:29), like the Python file does.
use crate::facade::{DEFAULT_MAX_CONTENT_LENGTH, MAX_FORM_SIZE};

/// The default csrf token lifetime, a salt against BREACH (`CSRF_TOKEN_SALT`).
pub const CSRF_TOKEN_SALT: i64 = 60 * 60 * 24 * 365; // 1 year

/// The number of session id bytes stored in the database and used for
/// calculating the csrf token (`STORED_SESSION_BYTES`, session.py — unit
/// http-session; mirrored here because `csrf_token` needs it and the unit
/// does not compile the rest of `session.py` yet).
pub const STORED_SESSION_BYTES: usize = 42;

/// The default lang to use when the browser doesn't specify it
/// (`DEFAULT_LANG`, session.py — unit http-session; mirrored here for
/// `default_lang`, same reason as [`STORED_SESSION_BYTES`]).
pub const DEFAULT_LANG: &str = "en_US";

// ---------------------------------------------------------------------------
// The raw HTTP request (the Python `HTTPRequest` of `_facade.py`)
// ---------------------------------------------------------------------------

/// The raw HTTP request the [`Request`] wraps (the Python `httprequest`).
///
/// werkzeug keeps a WSGI environ with CGI-style keys; the port keeps the
/// `http` crate's parts with the body fully buffered (docs/HTTP_DESIGN.md
/// §2). The size limits are the `_facade.py` constants, mutable like the
/// Python attributes the dispatcher adjusts.
#[derive(Debug)]
pub struct HttpRequest {
    /// The `http` request: method, URI, headers, and the buffered body.
    pub http: http::Request<Bytes>,
    /// The peer address (`remote_addr`), when known.
    pub remote_addr: Option<String>,
    /// `max_content_length` (the dispatcher lowers it per route).
    max_content_length: AtomicU64,
    /// `max_form_memory_size`.
    max_form_memory_size: AtomicU64,
}

impl Clone for HttpRequest {
    /// A manual `Clone`: the size limits are atomics, not cloneable fields.
    fn clone(&self) -> HttpRequest {
        HttpRequest {
            http: self.http.clone(),
            remote_addr: self.remote_addr.clone(),
            max_content_length: AtomicU64::new(self.max_content_length.load(Ordering::Relaxed)),
            max_form_memory_size: AtomicU64::new(self.max_form_memory_size.load(Ordering::Relaxed)),
        }
    }
}

impl HttpRequest {
    /// `HTTPRequest(environ)`.
    pub fn new(http: http::Request<Bytes>, remote_addr: Option<String>) -> HttpRequest {
        HttpRequest {
            http,
            remote_addr,
            max_content_length: AtomicU64::new(DEFAULT_MAX_CONTENT_LENGTH),
            max_form_memory_size: AtomicU64::new(MAX_FORM_SIZE),
        }
    }

    /// `method`.
    pub fn method(&self) -> &Method {
        self.http.method()
    }

    /// `path` (`PATH_INFO`).
    pub fn path(&self) -> &str {
        self.http.uri().path()
    }

    /// `query_string` (`QUERY_STRING`).
    pub fn query_string(&self) -> &str {
        self.http.uri().query().unwrap_or("")
    }

    /// `full_path`: the path including the query string.
    pub fn full_path(&self) -> String {
        let query_string = self.query_string();
        if query_string.is_empty() {
            self.path().to_string()
        } else {
            format!("{}?{}", self.path(), query_string)
        }
    }

    /// `headers`.
    pub fn headers(&self) -> &HeaderMap {
        self.http.headers()
    }

    /// The first value of a request header (`headers.get(name)`).
    pub fn header(&self, name: &str) -> Option<String> {
        http::header::HeaderName::try_from(name)
            .ok()
            .and_then(|name| self.http.headers().get(name))
            .and_then(|value| value.to_str().ok())
            .map(str::to_string)
    }

    /// `host` (the `Host` header).
    pub fn host(&self) -> Option<String> {
        self.header("host")
    }

    /// The request extensions: the server keeps the connection pieces there
    /// that the Python environ carried (`environ['socket']` of a websocket
    /// handshake, the `ConnectInfo` peer address of `REMOTE_ADDR`, ...). See
    /// `crate::ws` for the consumer.
    pub fn extensions(&self) -> &http::Extensions {
        self.http.extensions()
    }

    /// `get_data()`: the buffered body.
    pub fn body(&self) -> &Bytes {
        self.http.body()
    }

    /// `content_type`: the full header, parameters included.
    pub fn content_type(&self) -> String {
        self.header("content-type").unwrap_or_default()
    }

    /// `mimetype`: the content type without its parameters.
    pub fn mimetype(&self) -> String {
        partition_head(&self.content_type(), ";").trim().to_lowercase()
    }

    /// `content_length`.
    pub fn content_length(&self) -> Option<u64> {
        self.header("content-length")?.trim().parse().ok()
    }

    /// `max_content_length` (the upload limit, adjustable per route).
    pub fn max_content_length(&self) -> u64 {
        self.max_content_length.load(Ordering::Relaxed)
    }

    /// `max_content_length = ...`.
    pub fn set_max_content_length(&self, value: u64) {
        self.max_content_length.store(value, Ordering::Relaxed);
    }

    /// `max_form_memory_size`.
    pub fn max_form_memory_size(&self) -> u64 {
        self.max_form_memory_size.load(Ordering::Relaxed)
    }

    /// Build a `SendFileRequest` (odoo-tools) from the conditional-request
    /// headers, for `send_file` and for the `is_resource_modified` checks of
    /// the model code (`werkzeug.http.is_resource_modified(environ, ...)`).
    pub fn send_file_request(&self) -> odoo_tools::send_file::SendFileRequest {
        odoo_tools::send_file::SendFileRequest {
            method: self.method().as_str().to_string(),
            if_modified_since: self.header("if-modified-since"),
            if_none_match: self.header("if-none-match"),
            if_range: self.header("if-range"),
            if_match: self.header("if-match"),
            range: self.header("range"),
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers ported from werkzeug / babel
// ---------------------------------------------------------------------------

/// Python `str.partition(sep)[0]`: the part before the first separator.
fn partition_head<'a>(s: &'a str, sep: &str) -> &'a str {
    s.split_once(sep).map_or(s, |(head, _)| head)
}

/// The q values of an `Accept` header (`_q_value_re`, fullmatch).
static Q_VALUE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^-?\d+(\.\d+)?$").unwrap());

/// `parse_accept_header(header, LanguageAccept).best`: parse an
/// `Accept-Language` header and return its best (first) value.
///
/// Items with an invalid `q` value are skipped (RFC 9110, werkzeug 2.3+);
/// the others are sorted by specificity then quality, descending, keeping
/// the initial order for equal keys (`Accept.best` returns `self[0][0]`).
pub fn parse_accept_language_best(header: &str) -> Option<String> {
    let mut items: Vec<(String, f64)> = Vec::new();
    for item in header.split(',') {
        let mut parts = item.split(';');
        let value = parts.next().unwrap_or("").trim().to_string();
        if value.is_empty() {
            continue;
        }
        let mut q = 1.0;
        let mut invalid = false;
        for option in parts {
            let option = option.trim();
            if let Some((name, q_value)) = option.split_once('=') {
                if name.trim() != "q" {
                    continue;
                }
                let q_value = q_value.trim();
                if !Q_VALUE_RE.is_match(q_value) {
                    invalid = true;
                    break;
                }
                let parsed: f64 = q_value.parse().unwrap_or(f64::NAN);
                if !(0.0..=1.0).contains(&parsed) {
                    invalid = true;
                    break;
                }
                q = parsed;
            }
        }
        if invalid {
            continue;
        }
        items.push((value, q));
    }
    // sorted by (specificity, quality), reverse, stable
    items.sort_by(|a, b| {
        let a_specific = a.0 != "*";
        let b_specific = b.0 != "*";
        b_specific.cmp(&a_specific).then(
            b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal),
        )
    });
    items.into_iter().next().map(|(value, _)| value)
}

/// `babel.core.LOCALE_ALIASES` (babel 2.19): locale-less language codes are
/// resolved to a default full locale.
static LOCALE_ALIASES: Lazy<std::collections::HashMap<&'static str, &'static str>> = Lazy::new(|| {
    [
        ("ar", "ar_SY"), ("bg", "bg_BG"), ("bs", "bs_BA"), ("ca", "ca_ES"), ("cs", "cs_CZ"),
        ("da", "da_DK"), ("de", "de_DE"), ("el", "el_GR"), ("en", "en_US"), ("es", "es_ES"),
        ("et", "et_EE"), ("fa", "fa_IR"), ("fi", "fi_FI"), ("fr", "fr_FR"), ("gl", "gl_ES"),
        ("he", "he_IL"), ("hu", "hu_HU"), ("id", "id_ID"), ("is", "is_IS"), ("it", "it_IT"),
        ("ja", "ja_JP"), ("km", "km_KH"), ("ko", "ko_KR"), ("lt", "lt_LT"), ("lv", "lv_LV"),
        ("mk", "mk_MK"), ("nl", "nl_NL"), ("nn", "nn_NO"), ("no", "nb_NO"), ("pl", "pl_PL"),
        ("pt", "pt_PT"), ("ro", "ro_RO"), ("ru", "ru_RU"), ("sk", "sk_SK"), ("sl", "sl_SI"),
        ("sv", "sv_SE"), ("th", "th_TH"), ("tr", "tr_TR"), ("uk", "uk_UA"),
    ]
    .into_iter()
    .collect()
});

/// `babel.core.parse_locale(identifier, sep='-')`: the `(language, territory,
/// script, variant)` tuple, or `Err` where babel raises `ValueError`.
///
/// Deliberate difference: babel also checks the locale exists in its CLDR
/// data; the port has no such database and validates the shape only (see the
/// status file).
pub fn parse_locale(
    identifier: &str,
) -> Result<(String, Option<String>, Option<String>, Option<String>), ()> {
    if identifier.is_empty() {
        return Err(());
    }
    let identifier = partition_head(identifier, "@");
    let identifier = identifier.split('.').next().unwrap_or("");
    let mut parts: Vec<&str> = identifier.split('-').collect();
    let lang = parts.remove(0).to_lowercase();
    if lang.is_empty() || !lang.chars().all(|c| c.is_alphabetic()) {
        return Err(());
    }

    let mut script = None;
    let mut territory = None;
    let mut variant = None;
    if let Some(first) = parts.first() {
        if first.len() == 4 && first.chars().all(|c| c.is_alphabetic()) {
            script = Some(parts.remove(0).to_string());
        }
    }
    if let Some(first) = parts.first() {
        if first.len() == 2 && first.chars().all(|c| c.is_alphabetic()) {
            territory = Some(parts.remove(0).to_uppercase());
        } else if first.len() == 3 && first.chars().all(|c| c.is_ascii_digit()) {
            territory = Some(parts.remove(0).to_string());
        }
    }
    if let Some(first) = parts.first() {
        if (first.len() == 4 && first.starts_with(|c: char| c.is_ascii_digit()))
            || (first.len() >= 5 && first.starts_with(|c: char| c.is_alphabetic()))
        {
            variant = parts.pop().map(str::to_uppercase);
        }
    }
    if !parts.is_empty() {
        return Err(());
    }
    Ok((lang, territory, script, variant))
}

/// `best_lang`: the `accept_languages.best` of the request resolved through
/// babel (`parse_locale` + `LOCALE_ALIASES`), or `None` when the header is
/// missing or the locale unknown.
pub fn accept_language_to_locale(header: Option<&str>) -> Option<String> {
    let lang = parse_accept_language_best(header?)?;
    match parse_locale(&lang) {
        Ok((code, Some(territory), _, _)) => Some(format!("{code}_{territory}")),
        Ok((code, None, _, _)) => LOCALE_ALIASES.get(code.as_str()).map(|l| l.to_string()),
        Err(()) => None,
    }
}

/// Parse a `Cookie` header the way werkzeug's `parse_cookie` does: values in
/// order, double-quoted values unquoted (with `\NNN` octal escapes decoded).
pub fn parse_cookie_header(header: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let cookie = format!("{header};");
    let bytes = cookie.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        // key: `[^=;]*`
        let start = i;
        while i < bytes.len() && bytes[i] != b'=' && bytes[i] != b';' {
            i += 1;
        }
        let key = String::from_utf8_lossy(&bytes[start..i]).trim().to_string();
        let mut value = String::new();
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            // value: a double-quoted string (with backslash escapes) or
            // anything up to the next `;`
            if i < bytes.len() && bytes[i] == b'"' {
                i += 1;
                let mut raw: Vec<u8> = Vec::new();
                while i < bytes.len() {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        raw.push(bytes[i + 1]);
                        i += 2;
                    } else if bytes[i] == b'"' {
                        i += 1;
                        break;
                    } else {
                        raw.push(bytes[i]);
                        i += 1;
                    }
                }
                value = String::from_utf8_lossy(&raw).to_string();
            } else {
                let start = i;
                while i < bytes.len() && bytes[i] != b';' {
                    i += 1;
                }
                value = String::from_utf8_lossy(&bytes[start..i]).trim().to_string();
            }
        }
        if i < bytes.len() && bytes[i] == b';' {
            i += 1;
        }
        if key.is_empty() {
            continue;
        }
        out.push((key, value));
    }
    out
}

/// `url_encode(query)`: percent-encode the keys and values and join them with
/// `&`; `None` values are skipped, everything else goes through `str()`.
pub fn url_encode(query: &Object) -> String {
    query
        .iter()
        .filter(|(_, value)| !value.is_null())
        .map(|(key, value)| {
            format!("{}={}", urlencoding::encode(key), urlencoding::encode(&value.to_string()))
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// `url_parse(location).replace(scheme='', netloc='')`: drop the scheme and
/// the authority of an URL, keeping the path, query and fragment. Like
/// werkzeug, `//host/path` (a protocol-relative URL) has a netloc too.
fn split_scheme_netloc(location: &str) -> &str {
    let mut rest = location;
    // the scheme comes before the first `:` and any `/?#`
    let head_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let head = &rest[..head_end];
    if let Some((scheme, _)) = head.split_once(':') {
        let is_scheme = !scheme.is_empty()
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        if is_scheme {
            rest = &rest[head.len() + 1..];
        }
    }
    // the netloc is the authority of a `//` prefix, scheme or not
    if let Some(after) = rest.strip_prefix("//") {
        let netloc_end = after.find(['/', '?', '#']).unwrap_or(after.len());
        rest = &after[netloc_end..];
    }
    rest
}

/// `Request.redirect(location, local=True)` sanitization:
/// `url_parse(location).replace(scheme='', netloc='').to_url().lstrip('/\\')`
/// then `'/' + urlsplit(location).geturl().lstrip('/\\')`.
fn to_local_location(location: &str) -> String {
    format!("/{}", split_scheme_netloc(location).trim_start_matches(['/', '\\']))
}

/// The HMAC-SHA1 hex digest used by the csrf tokens
/// (`hmac.new(secret.encode('ascii'), msg, hashlib.sha1).hexdigest()`).
fn csrf_token_hmac(secret: &str, msg: &str) -> String {
    let mut mac = hmac::Hmac::<Sha1>::new_from_slice(secret.as_bytes())
        .expect("hmac accepts keys of any length");
    mac.update(msg.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

/// The signed message of a csrf token
/// (`f'{self.session.sid[:STORED_SESSION_BYTES]}{max_ts}'`). Slicing is by
/// characters, like Python.
fn csrf_token_message(sid: &str, max_ts: &str) -> String {
    let sid_prefix: String = sid.chars().take(STORED_SESSION_BYTES).collect();
    format!("{sid_prefix}{max_ts}")
}

/// The core of `validate_csrf`, without the database access (`secret`) so it
/// can be tested without a database.
fn csrf_token_is_valid(secret: &str, sid: &str, csrf: &str, now: i64) -> bool {
    let (hm, max_ts) = csrf.rsplit_once('o').unwrap_or(("", csrf));
    if !max_ts.is_empty() {
        match max_ts.parse::<i64>() {
            Ok(max_ts) if max_ts >= now => (),
            _ => return false,
        }
    }
    let msg = csrf_token_message(sid, max_ts);
    let hm_expected = csrf_token_hmac(secret, &msg);
    odoo_tools::misc::hash::consteq_str(hm, &hm_expected)
}

/// The response body of `fragment_to_query_string`: the client-side script
/// that turns the URL fragment into the query string and reloads.
static FRAGMENT_TO_QUERY_STRING_HTML: &str = r##"<!DOCTYPE html>
                <html><head><script>
                    (function() {
                        const url = window.location;
                        const fragment = url.hash.substring(1);  // remove the leading "#"
                        let new_url = url.pathname + url.search;
                        if(fragment.length !== 0) {
                            const separator = url.search ? (url.search === '?' ? '' : '&') : '?';
                            new_url = url.pathname + url.search + separator + fragment;
                        }
                        if (new_url == url.pathname) {
                            new_url = '/';
                        }
                        window.location = new_url;
                    })()
                </script></head><body></body></html>"##;

// ---------------------------------------------------------------------------
// Request
// ---------------------------------------------------------------------------

/// The route matched to the request (the `rule, args` of the Python `_match`):
/// the endpoint [`Route`] and the [`RouteArgs`] it bound
/// (docs/HTTP_DESIGN.md §3).
#[derive(Clone)]
pub struct MatchedRoute {
    /// The matched route (`rule.endpoint`).
    pub route: Route,
    /// The arguments bound by the routing rule and the query/form kwargs.
    pub args: RouteArgs,
}

/// Wrapper around the incoming HTTP request with deserialized request
/// parameters, session utilities and request dispatching logic.
#[derive(Clone)]
pub struct Request(Arc<RequestInner>);

struct RequestInner {
    /// The raw HTTP request (`self.httprequest`); replaced by `reroute`.
    httprequest: RwLock<HttpRequest>,
    /// The session (`self.session`, set by `_set_session_and_dbname`). The
    /// port starts with an empty session where Python has no attribute at
    /// all (see the status file, Deviations).
    session: RwLock<Session>,
    /// The session id (`session.sid`), set together with the session.
    session_id: RwLock<String>,
    /// The database name (`self.db`, set by the router).
    db: RwLock<Option<String>>,
    /// The registry of `db` (`self.registry`, set by `serve_db`).
    registry: RwLock<Option<Arc<Registry>>>,
    /// The environment (`self.env`, set by `serve_db` / `update_env`).
    env: RwLock<Option<Environment>>,
    /// The dispatcher serving the request (`self.dispatcher`, set by
    /// `_set_request_dispatcher`; the Python request starts with an
    /// `HttpDispatcher`).
    dispatcher: RwLock<Option<Arc<dyn Dispatcher>>>,
    /// The matched route and its arguments (Python: the `rule` / `args` of
    /// the match, kept on the request per the port's design).
    endpoint: RwLock<Option<MatchedRoute>>,
    /// The request parameters (`self.params`, set by the dispatcher).
    params: RwLock<Option<Object>>,
    /// The placeholder for the headers of the final response.
    future_response: FutureResponse,
    /// `best_lang` (`functools.cached_property`).
    best_lang: OnceLock<Option<String>>,
    /// `cookies` (`functools.cached_property`).
    cookies: OnceLock<Object>,
}

impl Request {
    /// `Request(httprequest)`.
    pub fn new(httprequest: HttpRequest) -> Request {
        Request(Arc::new(RequestInner {
            httprequest: RwLock::new(httprequest),
            session: RwLock::new(Session(Object::new())),
            session_id: RwLock::new(String::new()),
            db: RwLock::new(None),
            registry: RwLock::new(None),
            env: RwLock::new(None),
            dispatcher: RwLock::new(None),
            endpoint: RwLock::new(None),
            params: RwLock::new(None),
            future_response: FutureResponse::new(),
            best_lang: OnceLock::new(),
            cookies: OnceLock::new(),
        }))
    }

    /// `Request(http::Request<Bytes>, remote_addr)`: convenience constructor
    /// over [`HttpRequest::new`].
    pub fn from_http(http: http::Request<Bytes>, remote_addr: Option<String>) -> Request {
        Request::new(HttpRequest::new(http, remote_addr))
    }

    //
    // The raw request and the fields set during dispatching.
    //

    /// `self.httprequest`.
    pub fn httprequest(&self) -> HttpRequest {
        self.0.httprequest.read().expect("httprequest lock").clone()
    }

    /// `httprequest.max_content_length` (the dispatcher lowers it per route).
    pub fn max_content_length(&self) -> u64 {
        self.0.httprequest.read().expect("httprequest lock").max_content_length()
    }

    /// `httprequest.max_content_length = ...` (the dispatcher lowers it per
    /// route).
    pub fn set_max_content_length(&self, value: u64) {
        self.0
            .httprequest
            .read()
            .expect("httprequest lock")
            .set_max_content_length(value);
    }

    /// `self.httprequest.method`.
    pub fn method(&self) -> Method {
        self.httprequest().method().clone()
    }

    /// `self.httprequest.path`.
    pub fn path(&self) -> String {
        self.httprequest().path().to_string()
    }

    /// `self.httprequest.query_string`.
    pub fn query_string(&self) -> String {
        self.httprequest().query_string().to_string()
    }

    /// `self.httprequest.full_path`.
    pub fn full_path(&self) -> String {
        self.httprequest().full_path()
    }

    /// `self.httprequest.headers.get(name)`.
    pub fn header(&self, name: &str) -> Option<String> {
        self.httprequest().header(name)
    }

    /// `self.httprequest.body`.
    pub fn body_bytes(&self) -> Bytes {
        self.httprequest().body().clone()
    }

    /// `self.httprequest.remote_addr`.
    pub fn remote_addr(&self) -> Option<String> {
        self.httprequest().remote_addr.clone()
    }

    /// `self.db`.
    pub fn db(&self) -> Option<String> {
        self.0.db.read().expect("db lock").clone()
    }

    /// `self.db = ...` (the router's `_set_session_and_dbname`).
    pub fn set_db(&self, db: impl Into<String>) {
        *self.0.db.write().expect("db lock") = Some(db.into());
    }

    /// `self.registry`.
    pub fn registry(&self) -> Option<Arc<Registry>> {
        self.0.registry.read().expect("registry lock").clone()
    }

    /// `self.registry = ...` (`serve_db`).
    pub fn set_registry(&self, registry: Arc<Registry>) {
        *self.0.registry.write().expect("registry lock") = Some(registry);
    }

    /// `self.env`. The Python request has `env = None` until `serve_db` runs;
    /// the port returns an error instead of a `None` attribute.
    pub fn env(&self) -> OdooResult<Environment> {
        self.0
            .env
            .read()
            .expect("env lock")
            .clone()
            .ok_or_else(|| OdooError::internal("no environment on this request (set by serve_db)"))
    }

    /// `self.env = ...` (`serve_db`).
    pub fn set_env(&self, env: Environment) {
        *self.0.env.write().expect("env lock") = Some(env);
    }

    /// `self.session`.
    pub fn session(&self) -> Session {
        self.0.session.read().expect("session lock").clone()
    }

    /// `self.session = ...` (`_set_session_and_dbname`).
    pub fn set_session(&self, session: Session) {
        *self.0.session.write().expect("session lock") = session;
    }

    /// `self.session.sid`.
    pub fn session_id(&self) -> String {
        self.0.session_id.read().expect("session_id lock").clone()
    }

    /// `self.session.sid = ...` (`_set_session_and_dbname`).
    pub fn set_session_id(&self, session_id: impl Into<String>) {
        *self.0.session_id.write().expect("session_id lock") = session_id.into();
    }

    /// `self.dispatcher`.
    pub fn dispatcher(&self) -> OdooResult<Arc<dyn Dispatcher>> {
        self.0
            .dispatcher
            .read()
            .expect("dispatcher lock")
            .clone()
            .ok_or_else(|| {
                OdooError::internal("no dispatcher set on this request (set by _set_request_dispatcher)")
            })
    }

    /// `self.dispatcher = ...` (`_set_request_dispatcher`).
    pub fn set_dispatcher(&self, dispatcher: Arc<dyn Dispatcher>) {
        *self.0.dispatcher.write().expect("dispatcher lock") = Some(dispatcher);
    }

    /// The matched route and its arguments, when the routing matched.
    pub fn endpoint(&self) -> Option<MatchedRoute> {
        self.0.endpoint.read().expect("endpoint lock").clone()
    }

    /// Store the matched route (`serve_db`, after `_match`).
    pub fn set_endpoint(&self, endpoint: MatchedRoute) {
        *self.0.endpoint.write().expect("endpoint lock") = Some(endpoint);
    }

    /// `self.params`.
    pub fn params(&self) -> Option<Object> {
        self.0.params.read().expect("params lock").clone()
    }

    /// `self.params = ...` (the dispatchers).
    pub fn set_params(&self, params: Object) {
        *self.0.params.write().expect("params lock") = Some(params);
    }

    /// `self.future_response`.
    pub fn future_response(&self) -> &FutureResponse {
        &self.0.future_response
    }

    //
    // Getters and setters (requestlib.py:140)
    //

    /// `update_env(user=None, context=None, su=None)`: update the environment
    /// of the current request.
    ///
    /// - `user`: optional user id to change the current user
    /// - `context`: optional context dictionary to change the current context
    /// - `su`: optional boolean to change the superuser mode
    ///
    /// Python re-points `self.env.transaction.default_env` at the new
    /// environment; the port's transaction has no public setter for it (see
    /// the status file).
    pub fn update_env(&self, user: Option<i64>, context: Option<Object>, su: Option<bool>) -> OdooResult<()> {
        let env = self.env()?.derived(user, context, su)?;
        self.set_env(env);
        // Python: `threading.current_thread().uid = self.env.uid` — dropped:
        // the port has no thread globals, the task-local request carries the
        // identity (see the status file).
        Ok(())
    }

    /// `update_context(**overrides)`: override the environment context of the
    /// current request with the values of `overrides`. To replace the entire
    /// context, please use [`Request::update_env`] instead.
    pub fn update_context(&self, overrides: impl IntoContext) -> OdooResult<()> {
        let context = overrides.into_context(self.env()?.context());
        self.update_env(None, Some(context), None)
    }

    /// `context`: the environment context (`request.env.context`; the Python
    /// property is deprecated since 19.0 and its setter raised
    /// `NotImplementedError` — the port has no setter, use `update_context`).
    pub fn context(&self) -> OdooResult<Object> {
        Ok(self.env()?.context().clone())
    }

    /// `uid`: the environment user (`request.env.uid`; deprecated property).
    pub fn uid(&self) -> OdooResult<i64> {
        Ok(self.env()?.uid())
    }

    /// `cr`: the environment cursor (`request.env.cr`; deprecated property,
    /// the Python setter refused to replace the cursor).
    pub fn cr(&self) -> OdooResult<Cursor> {
        Ok(self.env()?.cr().clone())
    }

    /// `bearer_readonly`: whether the request carries a read-only API key in
    /// the `Authorization` header.
    pub fn bearer_readonly(&self) -> bool {
        if let Some(auth_header) = self.header("authorization") {
            // Python: `auth_scheme, *auth_params = auth_header.split(maxsplit=1)`
            let mut parts = auth_header.splitn(2, char::is_whitespace);
            let auth_scheme = parts.next().unwrap_or("");
            let auth_params = parts.next();
            return auth_scheme.eq_ignore_ascii_case("bearer")
                && auth_params.is_some_and(is_readonly_api_key);
        }
        false
    }

    /// `best_lang`: the best language of the `Accept-Language` header,
    /// resolved to an Odoo locale (`functools.cached_property`).
    pub fn best_lang(&self) -> Option<String> {
        self.0
            .best_lang
            .get_or_init(|| {
                let header = self.header("accept-language");
                accept_language_to_locale(header.as_deref())
            })
            .clone()
    }

    /// `cookies`: the request cookies (`functools.cached_property`); the
    /// first value of a repeated key wins, like a `MultiDict`.
    ///
    /// When the database is known, Python first runs
    /// `registry['ir.http']._sanitize_cookies(cookies)` on the mutable
    /// `MultiDict` (requestlib.py:230). A model method cannot mutate a
    /// `Value` argument in place, so the port's convention is that the hook
    /// receives the cookies dict and returns the sanitized one; `None` keeps
    /// the dict as it was (the base hook is `pass`). Like the Python cached
    /// property, the first access wins: a cookie read before the database is
    /// set is never sanitized.
    pub async fn cookies(&self) -> Object {
        if let Some(cookies) = self.0.cookies.get() {
            return cookies.clone();
        }
        let mut cookies = Object::new();
        if let Some(header) = self.header("cookie") {
            for (key, value) in parse_cookie_header(&header) {
                cookies.entry(key).or_insert(Value::from(value));
            }
        }
        // `if self.registry: self.registry['ir.http']._sanitize_cookies(cookies)`
        // -- the environment exists exactly when the registry does (`serve_db`
        // sets both), and gives the model handle.
        if let Ok(env) = self.env() {
            let sanitized = env
                .model("ir.http")
                .call("_sanitize_cookies", &[Value::Object(cookies.clone())], &Object::new())
                .await;
            if let Ok(Ret::Value(Value::Object(sanitized))) = sanitized {
                cookies = sanitized;
            }
        }
        let _ = self.0.cookies.set(cookies.clone());
        cookies
    }

    //
    // Helpers (requestlib.py:233)
    //

    /// `database_secret()`: the `database.secret` config parameter, read with
    /// superuser rights through `ir.config_parameter`.
    async fn database_secret(&self) -> OdooResult<String> {
        let ret = self
            .env()?
            .model("ir.config_parameter")
            .sudo(true)
            .call("get_str", &[v!("database.secret")], &Object::new())
            .await?;
        let secret = match ret {
            Ret::Value(value) => value.as_str().unwrap_or_default().to_string(),
            _ => String::new(),
        };
        if secret.is_empty() {
            return Err(OdooError::internal(
                "CSRF protection requires a configured database secret",
            ));
        }
        Ok(secret)
    }

    /// `csrf_token(time_limit=None)`: generate and return a CSRF token for
    /// the current session.
    ///
    /// - `time_limit`: the CSRF token should only be valid for the specified
    ///   duration (in seconds), by default 48h... actually `None` for the
    ///   token to be valid as long as the current user's session is (the
    ///   distant one-year expiry acts as a salt, e.g. vs BREACH).
    ///
    /// Returns an ASCII token string.
    pub async fn csrf_token(&self, time_limit: Option<i64>) -> OdooResult<String> {
        let secret = self.database_secret().await?;
        // if no `time_limit` => distant 1y expiry so max_ts acts as salt, e.g. vs BREACH
        let max_ts = Utc::now().timestamp() + time_limit.unwrap_or(CSRF_TOKEN_SALT);
        let msg = csrf_token_message(&self.session_id(), &max_ts.to_string());
        let hm = csrf_token_hmac(&secret, &msg);
        Ok(format!("{hm}o{max_ts}"))
    }

    /// `validate_csrf(csrf)`: is the given csrf token valid? Returns `true`
    /// when valid, `false` when not.
    pub async fn validate_csrf(&self, csrf: &str) -> OdooResult<bool> {
        if csrf.is_empty() {
            return Ok(false);
        }
        let secret = self.database_secret().await?;
        Ok(csrf_token_is_valid(&secret, &self.session_id(), csrf, Utc::now().timestamp()))
    }

    /// `default_context()`: the evaluation context a fresh session would
    /// start with.
    pub fn default_context(&self) -> OdooResult<Object> {
        // Python: `dict(get_default_session()['context'], lang=self.default_lang())`
        let _ = self.default_lang();
        todo!("TODO(port): requestlib.py:287 uses session.get_default_session (unit http-session)")
    }

    /// `default_lang()`: the default user language according to the request
    /// specification: the preferred language if specified or `en_US`.
    pub fn default_lang(&self) -> String {
        self.best_lang().unwrap_or_else(|| DEFAULT_LANG.to_string())
    }

    /// `get_http_params()`: extract key=value pairs from the query string and
    /// the forms present in the body (both application/x-www-form-urlencoded
    /// and multipart/form-data), merged in that order
    /// (`{**args, **form, **files}`).
    ///
    /// The werkzeug attributes `httprequest.form` / `httprequest.files` have
    /// no separate port: nothing else in `odoo/http` consumes them, the
    /// dispatchers read `params` (see the status file).
    pub async fn get_http_params(&self) -> OdooResult<Object> {
        let mut params = self.http_args();
        if self.form_methods_allows_parsing() {
            let mimetype = self.httprequest().mimetype();
            if mimetype == "application/x-www-form-urlencoded" {
                for (key, value) in form_urlencoded::parse(self.body_bytes().as_ref()) {
                    params.insert(key.into_owned(), Value::from(value.into_owned()));
                }
            } else if mimetype == "multipart/form-data" {
                for part in self.parse_multipart().await? {
                    match part.filename {
                        Some(filename) => {
                            // Python collects `FileStorage` objects; the port
                            // represents an uploaded file as an object with
                            // the keys `filename`, `content_type` and `data`
                            // (binary) — see the status file, Deviations.
                            let mut file = Object::new();
                            file.insert("filename".into(), Value::from(filename));
                            file.insert("content_type".into(), part.content_type.map(Value::from).unwrap_or(null));
                            file.insert("data".into(), Value::binary(part.data.unwrap_or_default()));
                            params.insert(part.name, Value::Object(file));
                        }
                        None => {
                            params.insert(part.name, Value::from(part.text));
                        }
                    }
                }
            }
        }
        Ok(params)
    }

    /// `httprequest.args`: the key/value pairs of the query string; the first
    /// value of a repeated key wins, like a `MultiDict`.
    pub fn http_args(&self) -> Object {
        let mut args = Object::new();
        for (key, value) in form_urlencoded::parse(self.query_string().as_bytes()) {
            args.entry(key.into_owned()).or_insert(Value::from(value.into_owned()));
        }
        args
    }

    /// `httprequest.files.getlist(name)`: every uploaded file of the
    /// multipart body whose field is named ``name``, in the order of the
    /// body (the `FileStorage` objects of werkzeug, as the port's
    /// `{filename, content_type, data}` objects — see
    /// [`Request::get_http_params`], which keeps only one value per key).
    pub async fn get_http_files(&self, name: &str) -> OdooResult<Vec<Object>> {
        let mut files = Vec::new();
        if self.form_methods_allows_parsing() && self.httprequest().mimetype() == "multipart/form-data" {
            for part in self.parse_multipart().await? {
                if part.name != name {
                    continue;
                }
                // only the file parts land in `httprequest.files`
                let Some(filename) = part.filename else { continue };
                let mut file = Object::new();
                file.insert("filename".into(), Value::from(filename));
                file.insert("content_type".into(), part.content_type.map(Value::from).unwrap_or(null));
                file.insert("data".into(), Value::binary(part.data.unwrap_or_default()));
                files.push(file);
            }
        }
        Ok(files)
    }

    /// The methods whose body werkzeug parses into `form` / `files`.
    fn form_methods_allows_parsing(&self) -> bool {
        matches!(self.method(), Method::POST | Method::PUT | Method::PATCH | Method::DELETE)
    }

    /// The parts of a multipart/form-data body. `filename` is `None` for the
    /// plain form fields.
    async fn parse_multipart(&self) -> OdooResult<Vec<MultipartPart>> {
        let content_type = self.httprequest().content_type();
        let http = http::Request::builder()
            .method(self.method())
            .header(CONTENT_TYPE, content_type)
            .extension(axum::extract::DefaultBodyLimit::max(usize::MAX))
            .body(axum::body::Body::from(self.body_bytes()))
            .map_err(|e| OdooError::internal(format!("invalid multipart request: {e}")))?;
        let mut multipart =
            <axum::extract::Multipart as axum::extract::FromRequest<()>>::from_request(http, &())
                .await
                .map_err(|rejection| OdooError::internal(rejection.body_text()))?;

        let mut parts = Vec::new();
        while let Some(field) = multipart
            .next_field()
            .await
            .map_err(|e| OdooError::internal(format!("invalid multipart body: {e}")))?
        {
            let name = field
                .name()
                .ok_or_else(|| OdooError::internal("multipart field without a name"))?
                .to_string();
            let filename = field.file_name().map(str::to_string);
            let content_type = field.content_type().map(str::to_string);
            let (text, data) = if filename.is_some() {
                let data = field
                    .bytes()
                    .await
                    .map_err(|e| OdooError::internal(format!("invalid multipart body: {e}")))?;
                (String::new(), Some(data))
            } else {
                let text = field
                    .text()
                    .await
                    .map_err(|e| OdooError::internal(format!("invalid multipart body: {e}")))?;
                (text, None)
            };
            parts.push(MultipartPart { name, text, filename, content_type, data });
        }
        Ok(parts)
    }

    /// `get_json_data()`: the JSON body of the request
    /// (`json.loads(httprequest.get_data(as_text=True))`).
    pub fn get_json_data(&self) -> OdooResult<Value> {
        let body = self.body_bytes();
        let text = std::str::from_utf8(&body)
            .map_err(|e| OdooError::internal(format!("request body is not UTF-8: {e}")))?;
        scriptsafe.loads(text)
    }

    /// `make_response(data, headers=None, cookies=None, status=200)`: helper
    /// for non-HTML responses, or HTML responses with custom response
    /// headers or cookies.
    ///
    /// While handlers can just return the HTML markup of a page they want to
    /// send as a string, if non-HTML data is returned they need to create a
    /// complete response object, or the returned data will not be correctly
    /// interpreted by the clients.
    pub async fn make_response(
        &self,
        data: impl Into<ResponseBody>,
        headers: HeaderMap,
        cookies: Option<&Object>,
        status: u16,
    ) -> OdooResult<Response> {
        let mut response = Response::with(data, status, headers);
        if let Some(cookies) = cookies {
            for (key, value) in cookies {
                response
                    .set_cookie(
                        key,
                        &value.to_string(),
                        None,
                        CookieExpiration::Default,
                        Some("/"),
                        None,
                        false,
                        false,
                        None,
                        "required",
                    )
                    .await?;
            }
        }
        Ok(response)
    }

    /// `make_json_response(data, headers=None, cookies=None, status=200)`:
    /// helper for JSON responses, it json-serializes `data` and sets the
    /// Content-Type header accordingly if none is provided.
    pub async fn make_json_response(
        &self,
        data: &Value,
        headers: HeaderMap,
        cookies: Option<&Object>,
        status: u16,
    ) -> OdooResult<Response> {
        let data = json_dumps(data);

        let mut headers = headers;
        headers.insert(CONTENT_LENGTH, HeaderValue::from(data.len()));
        if !headers.contains_key(&CONTENT_TYPE) {
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"));
        }

        self.make_response(data, headers, cookies, status).await
    }

    /// `not_found(description=None)`: shortcut for an HTTP 404 (Not Found)
    /// response. Python returns a werkzeug `NotFound` exception; the port
    /// returns the error for the dispatcher to render.
    pub fn not_found(&self, description: Option<&str>) -> OdooError {
        let _ = self;
        OdooError::missing(description.unwrap_or(
            "The requested URL was not found on the server. \
             If you entered the URL manually please check your spelling and try again.",
        ))
    }

    /// `redirect(location, code=303, local=True)`.
    ///
    /// When a database is set, Python goes through
    /// `self.env['ir.http']._redirect(location, code)`; the base
    /// implementation is `werkzeug.utils.redirect(location, code=code,
    /// Response=Response)` (ir_http.py:509), which the port inlines because
    /// the ORM calling convention cannot return a `Response` (an addon
    /// override of `_redirect` must be wired by the integrator).
    pub async fn redirect(&self, location: &str, code: u16, local: bool) -> OdooResult<Response> {
        let location = if local { to_local_location(location) } else { location.to_string() };
        if self.db().is_some_and(|db| !db.is_empty()) {
            // Python: `return self.env['ir.http']._redirect(location, code)`
            self.werkzeug_redirect(&location, code)
        } else {
            self.werkzeug_redirect(&location, code)
        }
    }

    /// `werkzeug.utils.redirect(location, code, Response=Response)`.
    fn werkzeug_redirect(&self, location: &str, code: u16) -> OdooResult<Response> {
        let html_location = odoo_tools::misc::html_escape(&Value::from(location));
        let mut response = Response::new(format!(
            "<!doctype html>\n\
             <html lang=en>\n\
             <title>Redirecting...</title>\n\
             <h1>Redirecting...</h1>\n\
             <p>You should be redirected automatically to the target URL: \
             <a href=\"{html_location}\">{html_location}</a>. If not, click the link.\n"
        ));
        response.set_status(code);
        let value = HeaderValue::from_str(location)
            .map_err(|e| OdooError::internal(format!("invalid redirect location: {e}")))?;
        response.headers_mut().insert(LOCATION, value);
        Ok(response)
    }

    /// `redirect_query(location, query=None, code=303, local=True)`.
    pub async fn redirect_query(
        &self,
        location: &str,
        query: Option<&Object>,
        code: u16,
        local: bool,
    ) -> OdooResult<Response> {
        let mut location = location.to_string();
        if query.is_some_and(|query| !query.is_empty()) {
            location += &format!("?{}", url_encode(query.unwrap()));
        }
        self.redirect(&location, code, local).await
    }

    /// `render(template, qcontext=None, lazy=True, **kw)`: lazy render of a
    /// QWeb template.
    ///
    /// The actual rendering of the given template will occur at the end of
    /// the dispatching. Meanwhile, the template and/or qcontext can be
    /// altered or even replaced by a static response.
    ///
    /// - `template`: template to render
    /// - `qcontext`: rendering context to use
    /// - `lazy`: whether the template rendering should be deferred until the
    ///   last possible moment
    ///
    /// The Python `**kw` forwarded to the werkzeug response constructor has
    /// no equivalent here (see the status file).
    pub async fn render(
        &self,
        template: &str,
        qcontext: Option<Object>,
        lazy: bool,
    ) -> OdooResult<Response> {
        let mut response = Response::new(ResponseBody::Empty);
        response.set_default(Some(template), qcontext, None);
        if !lazy {
            let rendered = response.render().await?;
            return Ok(Response::new(rendered));
        }
        Ok(response)
    }

    /// `reroute(path, query_string=None)`: rewrite the current request URL
    /// using the new path and query string. This acts as a light redirection,
    /// it does not return a 3xx response to the browser but still changes the
    /// current URL.
    ///
    /// The PEP 3333 latin-1 encoding dance of the Python version is dropped:
    /// the port keeps unicode paths (see the status file).
    pub fn reroute(&self, path: &str, query_string: Option<&str>) -> OdooResult<()> {
        let query_string = match query_string {
            Some(query_string) => query_string.to_string(),
            // Python reads the environ of the *global* request; the port uses
            // its own query string.
            None => self.query_string(),
        };
        let old = self.httprequest();
        let path_and_query = if query_string.is_empty() {
            path.to_string()
        } else {
            format!("{path}?{query_string}")
        };
        let mut builder = http::Request::builder()
            .method(old.method().clone())
            .uri(path_and_query);
        for (name, value) in old.headers() {
            builder = builder.header(name, value);
        }
        let http = builder
            .body(old.body().clone())
            .map_err(|e| OdooError::internal(format!("invalid reroute target: {e}")))?;
        *self.0.httprequest.write().expect("httprequest lock") =
            HttpRequest::new(http, old.remote_addr.clone());
        // Python: `threading.current_thread().url = httprequest.url` — dropped
        // with the thread globals (see the status file).
        Ok(())
    }
}

/// `json.dumps(data, ensure_ascii=False, default=json_default)`: serialize a
/// `Value` the way the Python stdlib does (separators `', '` and `': '`, raw
/// UTF-8 output). `odoo_tools::json` only exposes the `scriptsafe` variant
/// (`ensure_ascii=True`, unit tools-b), so this formatter lives here.
pub fn json_dumps(data: &Value) -> String {
    use serde::Serialize;
    use serde_json::ser::Formatter;

    struct PythonJsonFormatter;

    macro_rules! separator_methods {
        () => {
            fn begin_array_value<W>(&mut self, writer: &mut W, first: bool) -> std::io::Result<()>
            where
                W: ?Sized + std::io::Write,
            {
                if !first {
                    writer.write_all(b", ")?;
                }
                Ok(())
            }

            fn begin_object_key<W>(&mut self, writer: &mut W, first: bool) -> std::io::Result<()>
            where
                W: ?Sized + std::io::Write,
            {
                if !first {
                    writer.write_all(b", ")?;
                }
                Ok(())
            }

            fn begin_object_value<W>(&mut self, writer: &mut W) -> std::io::Result<()>
            where
                W: ?Sized + std::io::Write,
            {
                writer.write_all(b": ")
            }
        };
    }

    impl Formatter for PythonJsonFormatter {
        separator_methods!();
    }

    let mut buf = Vec::new();
    let mut serializer = serde_json::Serializer::with_formatter(&mut buf, PythonJsonFormatter);
    // to_json() converts dates/binary to their string forms, the recursive
    // equivalent of `default=json_default`
    data.to_json()
        .serialize(&mut serializer)
        .unwrap_or_else(|e| unreachable!("in-memory JSON serialization failed: {e}"));
    String::from_utf8(buf).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Free functions
// ---------------------------------------------------------------------------

/// `borrow_request()`: get the current request and unexpose it from the local
/// stack.
///
/// The Python version is a deprecated context manager that temporarily sets
/// `request_var` to `None`; a task-local cannot be unset inside its own
/// scope, so the port returns the request and leaves it exposed (see the
/// status file, Deviations). It warns like the Python function.
pub fn borrow_request() -> Option<Request> {
    log::warn!("Use Context().run() to reset the context");
    root::request_opt()
}

/// `fragment_to_query_string(ignore=frozenset())`: decorate a controller
/// method to redirect the client, transforming the fragment into the query
/// string if no relevant query parameters can be found.
///
/// - `ignore`: query parameter keys that should be ignored in addition to
///   `debug` (which is always ignored) when checking if the query is empty.
///   e.g., `/page.html?debug=1` is considered empty and triggers the
///   "fragment to query" redirection.
///
/// The Python decorator wraps the endpoint function; the port wraps its
/// [`Handler`](crate::routing_map::Handler).
pub fn fragment_to_query_string(handler: crate::routing_map::Handler, ignore: &[&str]) -> crate::routing_map::Handler {
    // owned, so the wrapped handler stays `'static` like the `Handler` alias
    let ignore: HashSet<String> = ignore.iter().map(|s| s.to_string()).collect();
    Arc::new(move |req: &'_ Request, args: RouteArgs| -> crate::routing_map::BoxedHandler<'_> {
        // Python: `if not (kw.keys() - {'debug'} - ignore):`
        let relevant =
            args.kwargs.keys().any(|key| key != "debug" && !ignore.contains(key.as_str()));
        if !relevant {
            let response = Response::new(FRAGMENT_TO_QUERY_STRING_HTML);
            return Box::pin(async move { OdooResult::Ok(response) });
        }
        handler(req, args)
    })
}

/// `is_cors_preflight(request, endpoint)`: whether the request is a CORS
/// preflight for the given route (`routing.get('cors', False)` is falsy for
/// an empty value, like Python).
pub fn is_cors_preflight(request: &Request, endpoint: &Route) -> bool {
    request.method() == Method::OPTIONS && endpoint.cors.is_some_and(|cors| !cors.is_empty())
}

// ---------------------------------------------------------------------------
// multipart plumbing
// ---------------------------------------------------------------------------

/// One part of a multipart/form-data body.
struct MultipartPart {
    /// The field name (`name="..."` of the Content-Disposition).
    name: String,
    /// The text of a plain form field.
    text: String,
    /// The filename (`filename="..."`), `None` for plain form fields.
    filename: Option<String>,
    /// The part's own Content-Type.
    content_type: Option<String>,
    /// The raw bytes of a file part.
    data: Option<Bytes>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing_map::BoxedHandler;

    /// `[u8]::contains` takes a single item; this is the substring check.
    fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|window| window == needle)
    }

    fn request_for(method: &str, uri: &str, headers: &[(&str, &str)], body: &str) -> Request {
        request_for_bytes(method, uri, headers, body.as_bytes().to_vec())
    }

    fn request_for_bytes(method: &str, uri: &str, headers: &[(&str, &str)], body: Vec<u8>) -> Request {
        let mut builder = http::Request::builder().method(method).uri(uri);
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        Request::from_http(builder.body(Bytes::from(body)).unwrap(), None)
    }

    /// `is_cors_preflight`: OPTIONS on a route with a cors value, not for
    /// plain requests nor for routes without cors.
    #[test]
    fn test_is_cors_preflight() {
        let route = |cors: Option<&'static str>| Route {
            path: "/x",
            methods: &["GET"],
            type_: Default::default(),
            auth: Default::default(),
            csrf: None,
            readonly: crate::routing_map::Readonly::Fixed(false),
            save_session: None,
            cors,
            routing: Object::new().into(),
            handler: unreachable_handler(),
        };
        let request = request_for("OPTIONS", "/x", &[], "");
        assert!(is_cors_preflight(&request, &route(Some("*"))));
        assert!(!is_cors_preflight(&request, &route(None)));
        // an empty cors value is falsy, like `routing.get('cors', False)`
        assert!(!is_cors_preflight(&request, &route(Some(""))));
        let request = request_for("GET", "/x", &[], "");
        assert!(!is_cors_preflight(&request, &route(Some("*"))));
    }

    fn unreachable_handler() -> crate::routing_map::Handler {
        Arc::new(|_req: &Request, _args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async { Err(OdooError::internal("handler must not be called")) })
        })
    }

    /// `fragment_to_query_string`: an empty query returns the redirection
    /// page; `debug` alone is ignored too; real parameters call the handler;
    /// the `ignore` set extends the ignored keys.
    #[tokio::test]
    async fn test_fragment_to_query_string() {
        let handler: crate::routing_map::Handler = Arc::new(|_req: &Request, args: RouteArgs| {
            Box::pin(async move {
                Ok(Response::new(format!("called with {:?}", args.kwargs.keys().collect::<Vec<_>>())))
            })
        });

        async fn call(
            handler: &crate::routing_map::Handler,
            kwargs: Object,
            ignore: &[&str],
        ) -> OdooResult<Response> {
            let mut args = RouteArgs::default();
            args.kwargs = kwargs;
            let req = request_for("GET", "/page.html", &[], "");
            let handler = fragment_to_query_string(handler.clone(), ignore);
            handler(&req, args).await
        }

        // empty query: the client-side script
        let response = call(&handler, Object::new(), &[]).await.unwrap();
        assert!(response.data().unwrap().as_ref().starts_with(b"<!DOCTYPE html>"));
        // `debug` is always ignored
        let mut kwargs = Object::new();
        kwargs.insert("debug".into(), Value::from("1"));
        let response = call(&handler, kwargs.clone(), &[]).await.unwrap();
        assert!(response.data().unwrap().as_ref().starts_with(b"<!DOCTYPE html>"));
        // a real parameter reaches the handler (the kwargs keep `debug`)
        kwargs.insert("access_token".into(), Value::from("x"));
        let response = call(&handler, kwargs.clone(), &[]).await.unwrap();
        assert_eq!(response.data().unwrap().as_ref(), br#"called with ["debug", "access_token"]"#);
        // `ignore` extends the ignored keys
        let response = call(&handler, kwargs, &["access_token"]).await.unwrap();
        assert!(response.data().unwrap().as_ref().starts_with(b"<!DOCTYPE html>"));
    }

    /// `get_http_params` on a query string: values are strings, the first
    /// value of a repeated key wins.
    #[tokio::test]
    async fn test_get_http_params_query() {
        let request = request_for("GET", "/x?a=1&a=2&b=x%20y", &[], "");
        let params = request.get_http_params().await.unwrap();
        assert_eq!(params.get("a"), Some(&Value::from("1")));
        assert_eq!(params.get("b"), Some(&Value::from("x y")));
    }

    /// `get_http_params` with an urlencoded body: the body overrides the
    /// query string.
    #[tokio::test]
    async fn test_get_http_params_form() {
        let request = request_for(
            "POST",
            "/x?a=1",
            &[("Content-Type", "application/x-www-form-urlencoded")],
            "a=2&name=caf%C3%A9",
        );
        let params = request.get_http_params().await.unwrap();
        assert_eq!(params.get("a"), Some(&Value::from("2")));
        assert_eq!(params.get("name"), Some(&Value::from("caf\u{e9}")));

        // GET bodies are not parsed into the form
        let request = request_for(
            "GET",
            "/x",
            &[("Content-Type", "application/x-www-form-urlencoded")],
            "a=2",
        );
        let params = request.get_http_params().await.unwrap();
        assert!(params.get("a").is_none());
    }

    /// `get_http_params` with a multipart body: text fields go to the params,
    /// file fields become `{filename, content_type, data}` objects.
    #[tokio::test]
    async fn test_get_http_params_multipart() {
        let boundary = "----WebKitFormBoundaryOdooPort";
        let mut body: Vec<u8> = Vec::new();
        let crlf = b"\r\n";
        body.extend_from_slice(format!("--{boundary}").as_bytes());
        body.extend_from_slice(crlf);
        body.extend_from_slice(b"Content-Disposition: form-data; name=\"title\"");
        body.extend_from_slice(crlf);
        body.extend_from_slice(crlf);
        body.extend_from_slice(b"hello");
        body.extend_from_slice(crlf);
        body.extend_from_slice(format!("--{boundary}").as_bytes());
        body.extend_from_slice(crlf);
        body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"file\"; filename=\"a.png\"",
        );
        body.extend_from_slice(crlf);
        body.extend_from_slice(b"Content-Type: image/png");
        body.extend_from_slice(crlf);
        body.extend_from_slice(crlf);
        // the PNG magic, with its raw 0x89 first byte
        body.extend_from_slice(b"\x89PNG\r\n\x1a\nDATA");
        body.extend_from_slice(crlf);
        body.extend_from_slice(format!("--{boundary}--").as_bytes());
        body.extend_from_slice(crlf);
        let request = request_for_bytes(
            "POST",
            "/x",
            &[("Content-Type", &format!("multipart/form-data; boundary={boundary}"))],
            body,
        );
        let params = request.get_http_params().await.unwrap();
        assert_eq!(params.get("title"), Some(&Value::from("hello")));
        let file = params.get("file").and_then(Value::as_object).expect("file object");
        assert_eq!(file.get("filename"), Some(&Value::from("a.png")));
        assert_eq!(file.get("content_type"), Some(&Value::from("image/png")));
        assert_eq!(
            file.get("data").and_then(Value::as_binary),
            Some(b"\x89PNG\r\n\x1a\nDATA".as_ref())
        );
    }

    /// `get_http_files(name)` (`httprequest.files.getlist`): every file part
    /// named ``name``, in order, other names and plain fields skipped.
    #[tokio::test]
    async fn test_get_http_files_getlist() {
        let boundary = "----WebKitFormBoundaryOdooPort";
        let mut body: Vec<u8> = Vec::new();
        let crlf = b"\r\n";
        let part = |name: &str, filename: &str, content: &[u8], content_type: &str| {
            let mut chunk: Vec<u8> = Vec::new();
            chunk.extend_from_slice(format!("--{boundary}").as_bytes());
            chunk.extend_from_slice(crlf);
            chunk.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"").as_bytes(),
            );
            chunk.extend_from_slice(crlf);
            if !content_type.is_empty() {
                chunk.extend_from_slice(format!("Content-Type: {content_type}").as_bytes());
                chunk.extend_from_slice(crlf);
            }
            chunk.extend_from_slice(crlf);
            chunk.extend_from_slice(content);
            chunk.extend_from_slice(crlf);
            chunk
        };
        body.extend_from_slice(&part("ufile", "a.txt", b"first", "text/plain"));
        body.extend_from_slice(&part("other", "b.txt", b"skipped", "text/plain"));
        body.extend_from_slice(&part("ufile", "c.png", b"\x89PNG", "image/png"));
        // a plain field named `ufile` is not a file
        body.extend_from_slice(format!("--{boundary}").as_bytes());
        body.extend_from_slice(crlf);
        body.extend_from_slice(b"Content-Disposition: form-data; name=\"ufile\"");
        body.extend_from_slice(crlf);
        body.extend_from_slice(crlf);
        body.extend_from_slice(b"not a file");
        body.extend_from_slice(crlf);
        body.extend_from_slice(format!("--{boundary}--").as_bytes());
        body.extend_from_slice(crlf);
        let request = request_for_bytes(
            "POST",
            "/x",
            &[("Content-Type", &format!("multipart/form-data; boundary={boundary}"))],
            body,
        );
        let files = request.get_http_files("ufile").await.unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].get("filename"), Some(&Value::from("a.txt")));
        assert_eq!(files[0].get("content_type"), Some(&Value::from("text/plain")));
        assert_eq!(files[0].get("data").and_then(Value::as_binary), Some(b"first".as_ref()));
        assert_eq!(files[1].get("filename"), Some(&Value::from("c.png")));
        assert_eq!(files[1].get("data").and_then(Value::as_binary), Some(b"\x89PNG".as_ref()));
        // a missing name gives an empty list, like `getlist`
        assert!(request.get_http_files("missing").await.unwrap().is_empty());
    }

    /// `get_json_data` parses the buffered body.
    #[test]
    fn test_get_json_data() {
        let request = request_for("POST", "/x", &[], r#"{"jsonrpc": "2.0", "params": {}}"#);
        let data = request.get_json_data().unwrap();
        assert_eq!(data.get("jsonrpc"), Some(&Value::from("2.0")));
        assert!(request_for("POST", "/x", &[], "{invalid").get_json_data().is_err());
    }

    /// `best_lang`: territory codes, babel aliases for bare codes, and the
    /// quality ordering of the header.
    #[test]
    fn test_best_lang() {
        let request = request_for("GET", "/", &[("Accept-Language", "en-US")], "");
        assert_eq!(request.best_lang().as_deref(), Some("en_US"));

        let request = request_for("GET", "/", &[("Accept-Language", "fr")], "");
        // 'fr' has no territory: babel resolves it through LOCALE_ALIASES
        assert_eq!(request.best_lang().as_deref(), Some("fr_FR"));

        let request = request_for("GET", "/", &[("Accept-Language", "zh-Hans-CN")], "");
        assert_eq!(request.best_lang().as_deref(), Some("zh_CN"));

        // quality ordering: the highest quality wins
        let request = request_for("GET", "/", &[("Accept-Language", "fr-FR,en;q=0.5")], "");
        assert_eq!(request.best_lang().as_deref(), Some("fr_FR"));
        let request = request_for("GET", "/", &[("Accept-Language", "en;q=0.5, fr-FR")], "");
        assert_eq!(request.best_lang().as_deref(), Some("fr_FR"));

        // invalid q values are skipped
        let request = request_for("GET", "/", &[("Accept-Language", "en;q=abc, fr-FR")], "");
        assert_eq!(request.best_lang().as_deref(), Some("fr_FR"));

        // an unknown bare code has no babel alias
        let request = request_for("GET", "/", &[("Accept-Language", "xx")], "");
        assert_eq!(request.best_lang(), None);

        // no header at all
        let request = request_for("GET", "/", &[], "");
        assert_eq!(request.best_lang(), None);

        // the property is cached: a second call gives the same value
        assert_eq!(request.best_lang(), None);
    }

    /// `parse_locale` follows babel's shape rules.
    #[test]
    fn test_parse_locale() {
        assert!(matches!(parse_locale("zh-Hans-CN"), Ok((lang, territory, script, _))
            if lang == "zh" && territory.as_deref() == Some("CN") && script.as_deref() == Some("Hans")));
        assert!(matches!(parse_locale("en-150"), Ok((lang, territory, _, _))
            if lang == "en" && territory.as_deref() == Some("150")));
        assert!(matches!(parse_locale("en-us-posix"), Ok((lang, territory, _, variant))
            if lang == "en" && territory.as_deref() == Some("US") && variant.as_deref() == Some("POSIX")));
        // not only letters in the language: ValueError in babel
        assert!(parse_locale("not_a_LOCALE_String").is_err());
        assert!(parse_locale("ca-es-valencia").is_ok());
    }

    /// The cookies parse like werkzeug's: repeated keys keep the first value,
    /// quoted values are unquoted.
    #[tokio::test]
    async fn test_cookies() {
        let request = request_for(
            "GET",
            "/",
            &[("Cookie", r#"a=1; a=2; cids="1,2"; empty="#)],
            "",
        );
        let cookies = request.cookies().await;
        assert_eq!(cookies.get("a"), Some(&Value::from("1")));
        assert_eq!(cookies.get("cids"), Some(&Value::from("1,2")));
        assert_eq!(cookies.get("empty"), Some(&Value::from("")));
        assert!(cookies.get("missing").is_none());
    }

    /// `_sanitize_cookies` (requestlib.py:230): the `ir.http` hook runs on the
    /// parsed cookies once the database is known, and the sanitized dict it
    /// returns becomes the request cookies.
    #[tokio::test]
    async fn test_cookies_sanitize_hook() {
        use odoo_orm::environments::Environment;
        use odoo_orm::method::{Method, MethodFn};
        use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
        use odoo_orm::registry::Registry;

        odoo_orm::method! {
            /// Stand-in `ir.http._sanitize_cookies`: upper-cases the `cids`
            /// value and returns the dict (the mutation-in-place of Python).
            async fn sanitize_stub(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                let mut cookies = args.first().and_then(Value::as_object).cloned().unwrap_or_default();
                if let Some(Value::Str(cids)) = cookies.get("cids").cloned() {
                    cookies.insert("cids".into(), Value::from(cids.to_uppercase()));
                    return Ok(Ret::Value(Value::Object(cookies)));
                }
                Ok(Ret::None)
            }
        }

        let mut registry = Registry::init("test_cookies_hook", Vec::new());
        let mut ir_http = ModelClass::new("ir.http", ModelMeta::new("ir.http"));
        let sanitize: MethodFn = sanitize_stub;
        ir_http
            .methods
            .insert("_sanitize_cookies".to_string(), Arc::new(MethodChain::from_methods(vec![Method::new("_sanitize_cookies", sanitize)])));
        registry.set_model("ir.http", Arc::new(ir_http));
        let env = Environment::detached(Arc::new(registry));

        let request = request_for("GET", "/", &[("Cookie", "cids=1,2")], "");
        // without the database the raw cookies are served (and cached -- the
        // first access wins, like the Python cached_property)
        let cookies = request.cookies().await;
        assert_eq!(cookies.get("cids"), Some(&Value::from("1,2")));

        // a request whose database is set runs the hook
        let request = request_for("GET", "/", &[("Cookie", "cids=1,2")], "");
        request.set_env(env);
        let cookies = request.cookies().await;
        assert_eq!(cookies.get("cids"), Some(&Value::from("1,2".to_uppercase())));
        // the property is cached: the same dict comes back
        assert_eq!(request.cookies().await.get("cids"), Some(&Value::from("1,2".to_uppercase())));
    }

    /// `bearer_readonly`: a read-only api key in a Bearer header.
    #[test]
    fn test_bearer_readonly() {
        let ro_key = odoo_tools::api_key::new_api_key(true);
        let rw_key = odoo_tools::api_key::new_api_key(false);
        let request = request_for("GET", "/", &[("Authorization", &format!("Bearer {ro_key}"))], "");
        assert!(request.bearer_readonly());
        let request = request_for("GET", "/", &[("Authorization", &format!("bearer {rw_key}"))], "");
        assert!(!request.bearer_readonly());
        let request = request_for("GET", "/", &[("Authorization", &format!("Basic {ro_key}"))], "");
        assert!(!request.bearer_readonly());
        let request = request_for("GET", "/", &[("Authorization", "bearer")], "");
        assert!(!request.bearer_readonly());
        let request = request_for("GET", "/", &[], "");
        assert!(!request.bearer_readonly());
    }

    /// The csrf token round-trip: `csrf_token_is_valid` accepts its own
    /// tokens, refuses tampered ones, expired ones and garbage timestamps.
    #[test]
    fn test_csrf_token_validation() {
        let secret = "secret";
        let sid = "0123456789abcdef0123456789abcdef0123456789"; // 42 chars
        let now = 1_700_000_000;
        let msg = csrf_token_message(sid, &now.to_string());
        let token = format!("{}o{now}", csrf_token_hmac(secret, &msg));
        // valid at `max_ts` itself...
        assert!(csrf_token_is_valid(secret, sid, &token, now));
        // Python: `int(max_ts) < int(time.time())` — ... and expired as soon
        // as `now` goes past `max_ts`
        assert!(!csrf_token_is_valid(secret, sid, &token, now + 1));
        // tampered digest or timestamp
        assert!(!csrf_token_is_valid(secret, sid, &format!("{}o{now}", csrf_token_hmac("other", &msg)), now));
        assert!(!csrf_token_is_valid(secret, sid, &format!("deadbeefo{now}"), now));
        assert!(!csrf_token_is_valid(secret, sid, &format!("{token}x"), now));
        // garbage timestamp (ValueError in Python)
        assert!(!csrf_token_is_valid(secret, sid, &format!("{}o{msg}", csrf_token_hmac(secret, &msg)), now));
        // no separator: rpartition leaves the whole string as the timestamp
        assert!(!csrf_token_is_valid(secret, sid, "noseparator", now));
        // a different session id does not validate
        assert!(!csrf_token_is_valid(secret, "another", &token, now));
    }

    /// `csrf_token` itself needs the database secret; without a request
    /// environment it reports it instead of pretending to work.
    #[tokio::test]
    async fn test_csrf_token_requires_env() {
        let request = request_for("GET", "/", &[], "");
        assert!(request.csrf_token(None).await.is_err());
        assert!(request.validate_csrf("anythingo123").await.is_err());
    }

    /// `make_json_response`: body, content type, content length.
    #[tokio::test]
    async fn test_make_json_response() {
        let request = request_for("GET", "/", &[], "");
        let response = request
            .make_json_response(&v!({"a": 1, "b": v!([true, null])}), HeaderMap::new(), None, 200)
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.data().unwrap().as_ref(), br#"{"a": 1, "b": [true, null]}"#);
        let content_type = response.headers().get(http::header::CONTENT_TYPE).unwrap().to_str().unwrap();
        assert_eq!(content_type, "application/json; charset=utf-8");
        let content_length = response.headers().get(CONTENT_LENGTH).unwrap().to_str().unwrap();
        assert_eq!(content_length.parse::<usize>().unwrap(), response.data().unwrap().len());
    }

    /// `make_json_response` serializes dates like `json_default` and keeps
    /// the Python separators; non-ASCII stays raw (ensure_ascii=False).
    #[tokio::test]
    async fn test_make_json_response_shapes() {
        use chrono::NaiveDate;
        let d = NaiveDate::from_ymd_opt(2024, 1, 5).unwrap();
        let request = request_for("GET", "/", &[], "");
        let response = request
            .make_json_response(&Value::Date(d), HeaderMap::new(), None, 200)
            .await
            .unwrap();
        assert_eq!(response.data().unwrap().as_ref(), b"\"2024-01-05\"");

        let response = request
            .make_json_response(&Value::from("caf\u{e9}"), HeaderMap::new(), None, 200)
            .await
            .unwrap();
        assert_eq!(response.data().unwrap().as_ref(), "\"caf\u{e9}\"".as_bytes());
    }

    /// `make_response` with cookies: one Set-Cookie header per cookie, with
    /// the one-year default expiry.
    #[tokio::test]
    async fn test_make_response_cookies() {
        let request = request_for("GET", "/", &[], "");
        let mut cookies = Object::new();
        cookies.insert("a".into(), Value::from("1"));
        let response = request
            .make_response("ok", HeaderMap::new(), Some(&cookies), 200)
            .await
            .unwrap();
        let set_cookies: Vec<_> = response
            .headers()
            .get_all(http::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect();
        assert_eq!(set_cookies.len(), 1);
        // the one-year default expiry is an explicit Expires (a Max-Age would
        // need the caller to pass one)
        assert!(set_cookies[0].starts_with("a=1;"), "{}", set_cookies[0]);
        assert!(set_cookies[0].contains("Expires="), "{}", set_cookies[0]);
        assert!(!set_cookies[0].contains("Max-Age="), "{}", set_cookies[0]);
        assert!(set_cookies[0].contains("Path=/"), "{}", set_cookies[0]);
    }

    /// `redirect` without a database: a werkzeug-style redirect response with
    /// the sanitized location.
    #[tokio::test]
    async fn test_redirect() {
        let request = request_for("GET", "/", &[], "");
        let response = request.redirect("//evil.com/x", 303, true).await.unwrap();
        assert_eq!(response.status(), 303);
        let location = response.headers().get(http::header::LOCATION).unwrap().to_str().unwrap();
        assert_eq!(location, "/x");
        assert!(contains_bytes(response.data().unwrap().as_ref(), b"Redirecting..."));

        // local=False keeps the absolute location
        let response = request.redirect("https://odoo.com/web", 301, false).await.unwrap();
        let location = response.headers().get(http::header::LOCATION).unwrap().to_str().unwrap();
        assert_eq!(location, "https://odoo.com/web");
        assert_eq!(response.status(), 301);

        // relative locations are kept as is
        let response = request.redirect("/web#action=1", 303, true).await.unwrap();
        let location = response.headers().get(http::header::LOCATION).unwrap().to_str().unwrap();
        assert_eq!(location, "/web#action=1");
    }

    /// `redirect_query` appends the encoded query string.
    #[tokio::test]
    async fn test_redirect_query() {
        let request = request_for("GET", "/", &[], "");
        let mut query = Object::new();
        query.insert("a".into(), Value::from(1));
        query.insert("b".into(), Value::from("x y"));
        let response = request.redirect_query("/web", Some(&query), 303, true).await.unwrap();
        let location = response.headers().get(http::header::LOCATION).unwrap().to_str().unwrap();
        assert_eq!(location, "/web?a=1&b=x%20y");

        // an empty query appends nothing
        let response = request.redirect_query("/web", Some(&Object::new()), 303, true).await.unwrap();
        let location = response.headers().get(http::header::LOCATION).unwrap().to_str().unwrap();
        assert_eq!(location, "/web");
    }

    /// `not_found` produces the 404 error the dispatcher renders.
    #[test]
    fn test_not_found() {
        let request = request_for("GET", "/", &[], "");
        let error = request.not_found(None);
        assert_eq!(error.http_status(), 404);
        let error = request.not_found(Some("gone"));
        assert_eq!(error.to_string(), "gone");
    }

    /// `default_lang`: the best language, else the session module's default.
    #[test]
    fn test_default_lang() {
        let request = request_for("GET", "/", &[("Accept-Language", "fr-FR")], "");
        assert_eq!(request.default_lang(), "fr_FR");
        let request = request_for("GET", "/", &[], "");
        assert_eq!(request.default_lang(), DEFAULT_LANG);
    }

    /// `reroute` rewrites path and query string, keeping method, headers and
    /// body.
    #[test]
    fn test_reroute() {
        let request = request_for(
            "POST",
            "/web/login?redirect=%2Fweb",
            &[("X-Test", "1")],
            "body",
        );
        request.reroute("/web/login/local", None).unwrap();
        assert_eq!(request.path(), "/web/login/local");
        // the query string is kept when not given
        assert_eq!(request.query_string(), "redirect=%2Fweb");
        assert_eq!(request.method(), Method::POST);
        assert_eq!(request.header("x-test").as_deref(), Some("1"));
        assert_eq!(request.body_bytes().as_ref(), b"body");

        request.reroute("/other", Some("a=1")).unwrap();
        assert_eq!(request.full_path(), "/other?a=1");
    }

    /// The accessors of the dispatching state.
    #[test]
    fn test_request_state_accessors() {
        let request = request_for("GET", "/", &[], "");
        assert!(request.db().is_none());
        assert!(request.env().is_err());
        assert!(request.dispatcher().is_err());
        assert!(request.endpoint().is_none());
        assert!(request.params().is_none());

        request.set_db("mydb");
        assert_eq!(request.db().as_deref(), Some("mydb"));
        request.set_params(vals! {"a": 1});
        assert_eq!(request.params().unwrap().get("a"), Some(&Value::from(1)));
        // the raw limits of _facade.py
        assert_eq!(request.max_content_length(), DEFAULT_MAX_CONTENT_LENGTH);
        assert_eq!(request.httprequest().max_form_memory_size(), MAX_FORM_SIZE);
        request.set_max_content_length(1024);
        assert_eq!(request.max_content_length(), 1024);
    }

    /// Cloning a request shares the same state (Arc), like the Python object
    /// being the same object everywhere.
    #[test]
    fn test_request_clone_shares_state() {
        let request = request_for("GET", "/", &[], "");
        let clone = request.clone();
        request.set_db("db");
        assert_eq!(clone.db().as_deref(), Some("db"));
    }
}
