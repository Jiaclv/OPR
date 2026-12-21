//! Port of `odoo/http/response.py` (unit: http-core).
//!
//! The Python `Response` subclasses `werkzeug.wrappers.Response`; the port is
//! its own type (docs/HTTP_DESIGN.md §8): a status code, an ordered
//! [`HeaderMap`], a body and the QWeb lazy-rendering fields. `IntoResponse`
//! turns it into an axum response. The `Set-Cookie` serialization
//! ([`dump_cookie`]) is ported from werkzeug's `http.dump_cookie`, which has
//! no equivalent in the vendored dependencies.

use std::sync::Mutex;

use chrono::{Duration as ChronoDuration, NaiveDateTime, Utc};
use http::header::{CONTENT_TYPE, SET_COOKIE};
use http::{HeaderMap, HeaderValue, StatusCode};
use percent_encoding::{AsciiSet, CONTROLS};

use odoo::prelude::*;
use odoo_orm::method::Ret;

/// The default mimetype of a response (`default_mimetype`).
pub const DEFAULT_MIMETYPE: &str = "text/html";

/// The `charset` werkzeug appends to the default mimetype.
pub const DEFAULT_CHARSET: &str = "utf-8";

/// The default of the `expires` argument of `set_cookie` (Python: `-1`,
/// meaning "not provided -> one year").
pub const COOKIE_DEFAULT_EXPIRES_DAYS: i64 = 365;

/// The body of a response (the Python first argument of the `Response`
/// constructor, plus the streamed bodies produced for files).
#[derive(Debug)]
pub enum ResponseBody {
    /// No body (`None`).
    Empty,
    /// An in-memory body (`str` or `bytes`).
    Bytes(bytes::Bytes),
    /// A streamed body (file contents, see [`crate::stream::Stream`]).
    Stream(axum::body::Body),
}

impl ResponseBody {
    /// The buffered body, when the body is in memory (Python `get_data()`).
    pub fn as_bytes(&self) -> Option<&bytes::Bytes> {
        match self {
            ResponseBody::Empty => None,
            ResponseBody::Bytes(b) => Some(b),
            ResponseBody::Stream(_) => None,
        }
    }
}

impl From<String> for ResponseBody {
    fn from(s: String) -> ResponseBody {
        ResponseBody::Bytes(s.into())
    }
}

impl From<&str> for ResponseBody {
    fn from(s: &str) -> ResponseBody {
        ResponseBody::Bytes(s.as_bytes().to_vec().into())
    }
}

impl From<Vec<u8>> for ResponseBody {
    fn from(b: Vec<u8>) -> ResponseBody {
        ResponseBody::Bytes(b.into())
    }
}

impl From<&[u8]> for ResponseBody {
    fn from(b: &[u8]) -> ResponseBody {
        ResponseBody::Bytes(b.to_vec().into())
    }
}

/// The raw return value of an endpoint, before [`Response::load`] normalizes
/// it (Python: `Response | HTTPException | bytes | str | None`). Handlers
/// normally return a `Response` already; this covers the other shapes the
/// Python `load` accepts.
pub enum EndpointResult {
    /// A `Response` (ours) — returned as is.
    Response(Response),
    /// A werkzeug `HTTPException` (an `OdooError`): the Python `load` warns
    /// and re-raises it; the port returns the error.
    Error(OdooError),
    /// `bytes`.
    Bytes(Vec<u8>),
    /// `str`.
    Text(String),
    /// `None`.
    None,
}

/// The `expires` argument of `set_cookie` (Python passes `-1` for the
/// default, `None` for a session cookie, or a `datetime`).
pub enum CookieExpiration {
    /// Not provided (Python `expires=-1`): now + one year.
    Default,
    /// A session cookie (Python `expires=None`): no `Expires` attribute.
    Session,
    /// An explicit expiry date (assumed UTC, like `http_date`).
    At(NaiveDateTime),
}

/// Outgoing HTTP response with body, status, headers and qweb support.
///
/// In addition to the body/status/headers of the werkzeug response, the
/// constructor takes the parameters of the QWeb lazy rendering:
///
/// - `template`: template to render
/// - `qcontext`: rendering context to use
/// - `uid`: user id to use for the ir.ui.view render call, `None` to use the
///   request's user (the default)
///
/// these attributes are available on the response and can be altered at any
/// time before rendering.
#[derive(Debug)]
pub struct Response {
    /// The status code (`status_code`, an `int` in Python).
    status: u16,
    /// The headers (`headers`), in insertion order.
    headers: HeaderMap,
    /// The body (`data` / `response`).
    body: ResponseBody,
    /// The QWeb template to render (`template`).
    template: Option<String>,
    /// The rendering context (`qcontext`).
    qcontext: Object,
    /// The user id for the render call (`uid`).
    uid: Option<i64>,
}

impl Response {
    /// `Response(data, ...)`: a new response with the given body, the status
    /// 200 and the default mimetype `text/html; charset=utf-8`. Use
    /// [`Response::with`] for a custom status or headers (the Python keyword
    /// arguments), and [`Response::set_default`] for the QWeb parameters.
    pub fn new(data: impl Into<ResponseBody>) -> Response {
        Response::with(data, 200, HeaderMap::new())
    }

    /// `Response(data, status=..., headers=...)`.
    pub fn with(data: impl Into<ResponseBody>, status: u16, headers: HeaderMap) -> Response {
        let mut response = Response {
            status,
            headers,
            body: data.into(),
            template: None,
            qcontext: Object::new(),
            uid: None,
        };
        if !response.headers.contains_key(CONTENT_TYPE) {
            let value = format!("{DEFAULT_MIMETYPE}; charset={DEFAULT_CHARSET}");
            response.headers.insert(
                CONTENT_TYPE,
                HeaderValue::from_str(&value).expect("default content type is a valid header value"),
            );
        }
        response
    }

    /// `Response.load(result, fname="<function>")`: convert the return value
    /// of an endpoint into a Response.
    ///
    /// - `EndpointResult::Response`: returned as is;
    /// - `EndpointResult::Error`: logs a warning (`... returns an
    ///   HTTPException instead of raising it.`) and returns the error;
    /// - `EndpointResult::Bytes` / `Text` / `None`: wrapped in a new
    ///   [`Response`].
    ///
    /// `fname` is the endpoint function name where the result emanated from,
    /// used for logging.
    pub fn load(result: EndpointResult, fname: &str) -> OdooResult<Response> {
        match result {
            EndpointResult::Response(response) => Ok(response),
            EndpointResult::Error(error) => {
                log::warn!("{fname} returns an HTTPException instead of raising it.");
                Err(error)
            }
            EndpointResult::Bytes(bytes) => Ok(Response::new(bytes)),
            EndpointResult::Text(text) => Ok(Response::new(text)),
            EndpointResult::None => Ok(Response::new(ResponseBody::Empty)),
        }
    }

    /// `set_default(template=None, qcontext=None, uid=None)`: set the QWeb
    /// lazy-rendering attributes.
    pub fn set_default(
        &mut self,
        template: Option<impl Into<String>>,
        qcontext: Option<Object>,
        uid: Option<i64>,
    ) {
        self.template = template.map(Into::into);
        let mut qcontext = qcontext.unwrap_or_default();
        qcontext.insert("response_template".into(), self.template.clone().map(Value::from).unwrap_or(null));
        self.qcontext = qcontext;
        self.uid = uid;
    }

    /// `is_qweb`: whether a template is set.
    pub fn is_qweb(&self) -> bool {
        self.template.is_some()
    }

    /// `render()`: render the response's template, returns the result.
    pub async fn render(&self) -> OdooResult<String> {
        // Python: request.env["ir.ui.view"]._render_template(self.template, self.qcontext)
        let _ = (self.template.as_deref(), &self.qcontext, self.uid);
        todo!("TODO(port): response.py:92 uses ir.ui.view._render_template until the ir.qweb engine exists")
    }

    /// `flatten()`: force the rendering of the response's template, set the
    /// result as response body and unset `template`.
    pub async fn flatten(&mut self) -> OdooResult<()> {
        if self.template.is_some() {
            let rendered = self.render().await?;
            let mut data = match &self.body {
                ResponseBody::Empty | ResponseBody::Stream(_) => Vec::new(),
                ResponseBody::Bytes(b) => b.to_vec(),
            };
            data.extend_from_slice(rendered.as_bytes());
            self.body = ResponseBody::Bytes(data.into());
            self.template = None;
        }
        Ok(())
    }

    //
    // The attributes of the werkzeug response the dispatchers use.
    //

    /// `status_code`.
    pub fn status(&self) -> u16 {
        self.status
    }

    /// `status_code = ...`.
    pub fn set_status(&mut self, status: u16) {
        self.status = status;
    }

    /// `headers`.
    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    /// `headers`: mutable access, to add or replace headers.
    pub fn headers_mut(&mut self) -> &mut HeaderMap {
        &mut self.headers
    }

    /// `data`: the buffered body (`None` for a streamed or empty body).
    pub fn data(&self) -> Option<&bytes::Bytes> {
        self.body.as_bytes()
    }

    /// `set_data(...)`: replace the body with an in-memory value.
    pub fn set_data(&mut self, data: impl Into<ResponseBody>) {
        self.body = data.into();
    }

    /// Take the response apart (`IntoResponse`).
    pub fn into_parts(self) -> (u16, HeaderMap, ResponseBody) {
        (self.status, self.headers, self.body)
    }

    /// `set_cookie(key, value='', max_age=None, expires=-1, path='/',
    /// domain=None, secure=False, httponly=False, samesite=None,
    /// cookie_type='required')`.
    ///
    /// The default expires in Werkzeug is None, which means a session cookie.
    /// We want to continue to support the session cookie, but not by default.
    /// Now the default is arbitrary 1 year. So if you want a cookie of
    /// session, you have to explicitly pass `CookieExpiration::Session`.
    pub async fn set_cookie(
        &mut self,
        key: &str,
        value: &str,
        max_age: Option<i64>,
        expires: CookieExpiration,
        path: Option<&str>,
        domain: Option<&str>,
        secure: bool,
        httponly: bool,
        samesite: Option<&str>,
        cookie_type: &str,
    ) -> OdooResult<()> {
        let (expires, max_age) = cookie_expiration_and_max_age(expires, max_age, cookie_type).await?;
        let cookie = dump_cookie(key, value, max_age, expires, path, domain, secure, httponly, samesite)?;
        append_set_cookie(&mut self.headers, &cookie)
    }
}

/// `IntoResponse` for axum: the status, the headers and the body.
impl axum::response::IntoResponse for Response {
    fn into_response(self) -> axum::response::Response {
        let (status, headers, body) = self.into_parts();
        let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let body = match body {
            ResponseBody::Empty => axum::body::Body::empty(),
            ResponseBody::Bytes(bytes) => axum::body::Body::from(bytes),
            ResponseBody::Stream(body) => body,
        };
        (status, headers, body).into_response()
    }
}

/// `werkzeug.Response` mock class that only serves as placeholder for headers
/// to be injected in the final response (`FutureResponse`).
#[derive(Debug, Default)]
pub struct FutureResponse {
    /// The headers to inject (`headers`).
    headers: Mutex<HeaderMap>,
}

impl FutureResponse {
    /// `FutureResponse()`.
    pub fn new() -> FutureResponse {
        FutureResponse { headers: Mutex::new(HeaderMap::new()) }
    }

    /// The headers to inject in the final response (`post_dispatch` merges
    /// them into the response headers).
    pub fn headers(&self) -> HeaderMap {
        self.headers.lock().expect("future_response headers lock").clone()
    }

    /// `set_cookie(...)`: add a `Set-Cookie` header to the placeholder, with
    /// the same defaults as [`Response::set_cookie`].
    pub async fn set_cookie(
        &self,
        key: &str,
        value: &str,
        max_age: Option<i64>,
        expires: CookieExpiration,
        path: Option<&str>,
        domain: Option<&str>,
        secure: bool,
        httponly: bool,
        samesite: Option<&str>,
        cookie_type: &str,
    ) -> OdooResult<()> {
        let (expires, max_age) = cookie_expiration_and_max_age(expires, max_age, cookie_type).await?;
        let cookie = dump_cookie(key, value, max_age, expires, path, domain, secure, httponly, samesite)?;
        let mut headers = self.headers.lock().expect("future_response headers lock");
        append_set_cookie(&mut headers, &cookie)
    }
}

/// The shared prologue of `Response.set_cookie` and `FutureResponse.set_cookie`:
/// resolve the Python `expires == -1` default (now + one year) and force
/// `max_age = 0` when the `ir.http` model does not allow this cookie type.
async fn cookie_expiration_and_max_age(
    expires: CookieExpiration,
    max_age: Option<i64>,
    cookie_type: &str,
) -> OdooResult<(Option<NaiveDateTime>, Option<i64>)> {
    let expires = match expires {
        CookieExpiration::Default => {
            Some((Utc::now() + ChronoDuration::days(COOKIE_DEFAULT_EXPIRES_DAYS)).naive_utc())
        }
        CookieExpiration::Session => None,
        CookieExpiration::At(expires) => Some(expires),
    };
    // Python: `if request.db and not request.env['ir.http']._is_allowed_cookie(
    //             cookie_type): max_age = 0`
    let mut max_age = max_age;
    if let Some(request) = crate::root::request_opt() {
        if request.db().is_some() {
            let env = request.env()?;
            let allowed = env
                .model("ir.http")
                .call("_is_allowed_cookie", &[Value::from(cookie_type)], &Object::new())
                .await?;
            let allowed = match allowed {
                Ret::Value(value) => value.is_truthy(),
                _ => true,
            };
            if !allowed {
                max_age = Some(0);
            }
        }
    }
    Ok((expires, max_age))
}

/// Append a serialized cookie as a new `Set-Cookie` header value (werkzeug:
/// `self.headers.add("Set-Cookie", cookie)` — headers can hold several of
/// them).
fn append_set_cookie(headers: &mut HeaderMap, cookie: &str) -> OdooResult<()> {
    let value = HeaderValue::from_str(cookie)
        .map_err(|e| OdooError::internal(format!("invalid Set-Cookie value: {e}")))?;
    headers.append(SET_COOKIE, value);
    Ok(())
}

// ---------------------------------------------------------------------------
// dump_cookie: the Set-Cookie serialization of werkzeug (werkzeug/http.py)
// ---------------------------------------------------------------------------

/// Bytes of a cookie path that `quote(path, safe="%!$&'()*+,/:=@")` encodes:
/// everything but the unreserved characters and the safe list above.
static COOKIE_PATH_ENCODE_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b';')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

/// Bytes of a cookie value that `dump_cookie` slash-escapes
/// (`_cookie_slash_re`: `[\x00-\x19",;\\\x7f-\xff]`).
static COOKIE_VALUE_ESCAPE_BYTES: &[u8] = b"\x00\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a\x0b\x0c\x0d\x0e\x0f\x10\x11\x12\x13\x14\x15\x16\x17\x18\x19\",;\\";

/// `quote(path, safe="%!$&'()*+,/:=@")`.
fn quote_cookie_path(path: &str) -> String {
    percent_encoding::utf8_percent_encode(path, COOKIE_PATH_ENCODE_SET).to_string()
}

/// Whether a cookie value needs quoting (`_cookie_no_quote_re.fullmatch`).
fn cookie_value_needs_quoting(value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    !value.bytes().all(|b| {
        b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'!' | b'#'
                    | b'$'
                    | b'%'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b'-'
                    | b'.'
                    | b'/'
                    | b':'
                    | b'<'
                    | b'='
                    | b'>'
                    | b'?'
                    | b'@'
                    | b'['
                    | b']'
                    | b'^'
                    | b'`'
                    | b'{'
                    | b'|'
                    | b'}'
                    | b'~'
            )
    })
}

/// Slash-escape a cookie value (`_cookie_slash_map`: `"` -> `\"`, `\` ->
/// `\\`, every other byte matched by `_cookie_slash_re` -> 3 octal digits)
/// and wrap it in double quotes.
fn quote_cookie_value(value: &str) -> String {
    let mut out = String::from("\"");
    for &byte in value.as_bytes() {
        if byte == b'"' {
            out.push_str("\\\"");
        } else if byte == b'\\' {
            out.push_str("\\\\");
        } else if COOKIE_VALUE_ESCAPE_BYTES.contains(&byte) {
            out.push_str(&format!("\\{byte:03o}"));
        } else {
            out.push(byte as char);
        }
    }
    out.push('"');
    out
}

/// `dump_cookie(key, value='', max_age=None, expires=None, path='/',
/// domain=None, secure=False, httponly=False, sync_expires=True, max_size=4093,
/// samesite=None, partitioned=False)`: create a `Set-Cookie` header without
/// the `Set-Cookie:` prefix.
#[allow(clippy::too_many_arguments)]
pub fn dump_cookie(
    key: &str,
    value: &str,
    max_age: Option<i64>,
    expires: Option<NaiveDateTime>,
    path: Option<&str>,
    domain: Option<&str>,
    secure: bool,
    httponly: bool,
    samesite: Option<&str>,
) -> OdooResult<String> {
    let path = path.map(quote_cookie_path);
    // Python encodes the domain with IDNA; keep the ASCII forms, strip the
    // port and the leading dots (werkzeug 2.3+: "localhost" allowed).
    let domain = domain.map(|domain| {
        domain.split_once(':').map_or(domain, |(head, _)| head).trim_start_matches('.').to_string()
    });

    let mut expires = expires;
    if expires.is_none() && max_age.is_some() {
        // sync_expires: automatically set expires if max_age is defined but
        // expires not.
        expires = Some((Utc::now() + ChronoDuration::seconds(max_age.unwrap_or(0))).naive_utc());
    }

    let samesite = match samesite {
        Some(samesite) => {
            let samesite = titlecase(samesite);
            if !matches!(samesite.as_str(), "Strict" | "Lax" | "None") {
                return Err(OdooError::internal("SameSite must be 'Strict', 'Lax', or 'None'."));
            }
            Some(samesite)
        }
        None => None,
    };

    // Quote value if it contains characters not allowed by RFC 6265.
    // Slash-escape with three octal digits, which matches http.cookies.
    let value = if cookie_value_needs_quoting(value) {
        quote_cookie_value(value)
    } else {
        value.to_string()
    };

    let mut buf = format!("{key}={value}");
    for (name, attr) in [
        ("Domain", domain),
        ("Expires", expires.map(odoo_tools::send_file::http_date)),
        ("Max-Age", max_age.map(|v| v.to_string())),
    ] {
        if let Some(value) = attr {
            buf.push_str(&format!("; {name}={value}"));
        }
    }
    if secure {
        buf.push_str("; Secure");
    }
    if httponly {
        buf.push_str("; HttpOnly");
    }
    for (name, attr) in [("Path", path), ("SameSite", samesite)] {
        if let Some(value) = attr {
            buf.push_str(&format!("; {name}={value}"));
        }
    }

    // `max_size=4093`: warn when the header is bigger than the safe size.
    const MAX_SIZE: usize = 4093;
    if buf.len() > MAX_SIZE {
        log::warn!("The '{key}' cookie is too large ({} bytes); the browser may refuse it", buf.len());
    }

    Ok(buf)
}

/// Python `str.title()` on one word (`samesite.title()`).
fn titlecase(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => {
            let mut out: String = first.to_uppercase().collect();
            out.push_str(&chars.as_str().to_lowercase());
            out
        }
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Response(None)`: empty body, status 200, default content type.
    #[test]
    fn test_new_defaults() {
        let response = Response::new(ResponseBody::Empty);
        assert_eq!(response.status(), 200);
        assert!(!response.is_qweb());
        let content_type = response.headers().get(CONTENT_TYPE).unwrap().to_str().unwrap();
        assert_eq!(content_type, "text/html; charset=utf-8");
    }

    /// `Response.load`: responses pass through, bytes/str/None are wrapped,
    /// errors are warned and returned.
    #[test]
    fn test_load() {
        let response = Response::new("hello");
        let loaded = Response::load(EndpointResult::Response(response), "<function f>").unwrap();
        assert_eq!(loaded.data().unwrap().as_ref(), b"hello");

        let loaded = Response::load(EndpointResult::Text("ok".to_string()), "<function f>").unwrap();
        assert_eq!(loaded.data().unwrap().as_ref(), b"ok");

        let loaded = Response::load(EndpointResult::Bytes(vec![1, 2]), "<function f>").unwrap();
        assert_eq!(loaded.data().unwrap().as_ref(), &[1, 2]);

        let loaded = Response::load(EndpointResult::None, "<function f>").unwrap();
        assert!(loaded.data().is_none());

        let err =
            Response::load(EndpointResult::Error(OdooError::user("nope")), "<function f>").unwrap_err();
        assert!(err.is_user_error());
    }

    /// `set_default` stores the qcontext with the `response_template` key, as
    /// the Python constructor does.
    #[test]
    fn test_set_default_and_is_qweb() {
        let mut response = Response::new("");
        assert!(!response.is_qweb());
        response.set_default(Some("web.home"), Some(vals! {"a": 1}), None);
        assert!(response.is_qweb());
        assert_eq!(response.qcontext.get("a"), Some(&Value::from(1)));
        assert_eq!(response.qcontext.get("response_template"), Some(&Value::from("web.home")));
        // without a qcontext, an empty one is created
        let mut response = Response::new("");
        response.set_default(Some("x"), None, None);
        assert_eq!(response.qcontext.get("response_template"), Some(&Value::from("x")));
        response.set_default(None::<&str>, None, None);
        assert!(!response.is_qweb());
        assert_eq!(response.qcontext.get("response_template"), Some(&null));
    }

    /// `dump_cookie` with werkzeug's defaults (path=/); no max_age and no
    /// expires means no Expires/Max-Age attributes (the one-year default
    /// comes from `set_cookie`, not from `dump_cookie`).
    #[test]
    fn test_dump_cookie_defaults() {
        let cookie = dump_cookie("session_id", "abc", None, None, Some("/"), None, false, false, None).unwrap();
        assert_eq!(cookie, "session_id=abc; Path=/");
    }

    /// Cookie values with reserved characters are quoted and slash-escaped.
    #[test]
    fn test_dump_cookie_quoting() {
        let cookie =
            dump_cookie("k", "a b\"c,d;e\\f", None, None, Some("/"), None, false, false, None).unwrap();
        // `"` -> `\"`, `,` -> `\054`, `;` -> `\073`, `\` -> `\\` (http.cookies)
        assert_eq!(cookie, "k=\"a b\\\"c\\054d\\073e\\\\f\"; Path=/");
    }

    /// The attributes, in the order werkzeug writes them.
    #[test]
    fn test_dump_cookie_attributes() {
        let expires = chrono::DateTime::from_timestamp(1600000000, 0).unwrap().naive_utc();
        let cookie = dump_cookie(
            "k",
            "v",
            Some(3600),
            Some(expires),
            Some("/web"),
            Some(".Example.com:8080"),
            true,
            true,
            Some("lax"),
        )
        .unwrap();
        assert_eq!(
            cookie,
            "k=v; Domain=Example.com; Expires=Sun, 13 Sep 2020 12:26:40 GMT; Max-Age=3600; \
             Secure; HttpOnly; Path=/web; SameSite=Lax"
        );
    }

    /// `SameSite` validation, like the Python `dump_cookie`.
    #[test]
    fn test_dump_cookie_samesite_validation() {
        let err =
            dump_cookie("k", "v", None, None, Some("/"), None, false, false, Some("sideways")).unwrap_err();
        assert!(err.to_string().contains("SameSite must be"));
    }

    /// An invalid header value (a newline) is refused, not written silently.
    #[test]
    fn test_append_set_cookie_rejects_newlines() {
        let mut headers = HeaderMap::new();
        assert!(append_set_cookie(&mut headers, "k=v\r\nX: y").is_err());
    }
}
