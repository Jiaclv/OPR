//! Port of `odoo/tests/common.py` L2537-2619 (unit: tests-http): `Opener`,
//! `Response`, `Transport` and `JsonRpcException`.
//!
//! Python subclasses `requests.Session` (the cookie jar, the default headers,
//! the real HTTP machinery). The port builds the requests on `reqwest` and
//! keeps the session state (the cookies and the default headers) on
//! [`Opener`]; the real send of the Python (the `super().request(...)` inside
//! `Opener.request`) is [`Opener::wire_send`], and every outgoing request is
//! routed through [`super::mock_client::send`] so the `MockHTTPClient` stack
//! intercepts it exactly like the patched `Session.send`.

use std::future::Future;
use std::pin::Pin;
use std::sync::LazyLock;
use std::time::Duration;

use odoo::prelude::*;

use super::encoding;
use super::mock_client::{MockResponse, PreparedRequest};

/// The real send the mock stack falls back to (`_super_send =
/// requests.Session.send`): a prepared request in, the wire response out.
pub type ResponseFuture = Pin<Box<dyn Future<Output = OdooResult<MockResponse>> + Send>>;

/// The byte string `Response.raise_for_status` looks for (`b'<meta
/// name="generator" content="Odoo"/>' in self.content`).
const ODOO_GENERATOR: &[u8] = b"<meta name=\"generator\" content=\"Odoo\"/>";

/// The client that follows redirects (`allow_redirects=True`) — the pool of
/// the Python `Session`, shared by every opener like requests' one.
static CLIENT_FOLLOW: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::default())
        .build()
        .expect("a reqwest client")
});

/// The client that does not follow redirects (`allow_redirects=False`).
static CLIENT_NO_REDIRECT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("a reqwest client")
});

/// One cookie of the jar (`requests.cookies.RequestsCookieJar` entry): the
/// value plus the attributes the port keeps track of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cookie {
    /// the cookie value.
    pub value: String,
    /// the domain the cookie was set for (`cookies.set(name, value,
    /// domain=HOST)`).
    pub domain: Option<String>,
    /// the path the cookie was set for.
    pub path: Option<String>,
}

/// `Opener` (common.py:2537): a session flushing and clearing the current
/// transaction when starting a request.
///
/// This is likely necessary when we make a request to the server, as the
/// request is made with a test cursor, which uses a different cache than this
/// transaction.
///
/// Python subclasses `requests.Session`; the port composes the session state
/// (the cookie jar and the default headers) over the shared reqwest clients.
/// The `test_case` back-reference of the Python (`self.test_case =
/// http_case`) is not stored: the port passes the case to the one method that
/// needs it (the `Opener.request` body, `HttpCase::send_via_opener`),
/// otherwise the opener and the case would keep each other alive.
pub struct Opener {
    /// `self.cr` — the transaction cursor flushed around the requests.
    pub cr: odoo::sql_db::Cursor,
    /// `self.cookies` — the cookie jar (an ordered name map like requests').
    pub cookies: indexmap::IndexMap<String, Cookie>,
    /// `self.headers` — the default headers of the session.
    pub headers: indexmap::IndexMap<String, String>,
}

impl Opener {
    /// `Opener.__init__(self, http_case)` (common.py:2545): the case only
    /// provides the cursor here (`self.cr = http_case.cr`).
    pub fn new(cr: odoo::sql_db::Cursor) -> OdooResult<Opener> {
        Ok(Opener { cr, cookies: indexmap::IndexMap::new(), headers: indexmap::IndexMap::new() })
    }

    /// `self.cookies.set(name, value, domain=..., path=...)`.
    pub fn cookies_set(&mut self, name: &str, value: &str, domain: Option<&str>, path: Option<&str>) {
        self.cookies.insert(
            name.to_string(),
            Cookie {
                value: value.to_string(),
                domain: domain.map(str::to_string),
                path: path.map(str::to_string),
            },
        );
    }

    /// `self.cookies.get(name)`.
    pub fn cookies_get(&self, name: &str) -> Option<&Cookie> {
        self.cookies.get(name)
    }

    /// `self.cookies.pop(name, None)`.
    pub fn cookies_pop(&mut self, name: &str) -> Option<Cookie> {
        self.cookies.shift_remove(name)
    }

    /// The cookie header for a request to `url`: the session cookies whose
    /// domain is unset or equal to the url host, overridden by the
    /// per-request cookies (`requests` merges the request cookies over the
    /// session ones).
    fn cookie_header(&self, url: &str, request_cookies: &indexmap::IndexMap<String, String>) -> String {
        let host = super::mock_client::parse_url(url).host;
        let mut pairs: indexmap::IndexMap<String, String> = indexmap::IndexMap::new();
        for (name, cookie) in &self.cookies {
            match &cookie.domain {
                // a cookie without a domain matches everything (Python sets
                // them with `domain=''`, and requests sends them along)
                None => {
                    pairs.insert(name.clone(), cookie.value.clone());
                }
                Some(domain) if domain.is_empty() || domain == &host => {
                    pairs.insert(name.clone(), cookie.value.clone());
                }
                Some(_) => continue,
            };
        }
        for (name, value) in request_cookies {
            pairs.insert(name.clone(), value.clone());
        }
        pairs
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// The `super().request(*args, **kwargs)` of `Opener.request`
    /// (common.py:2553): build the prepared request the way `requests` does
    /// (the query params, the merged headers, the cookie header and the
    /// encoded body), then go through the mock stack — the patched
    /// `Session.send`.
    pub async fn real_send(&self, request: &OpenerRequest) -> OdooResult<MockResponse> {
        // the url, with the query params appended (`params`)
        let url = match &request.params {
            Some(params) if !params.is_empty() => {
                let mut url = reqwest::Url::parse(&request.url)
                    .map_err(|e| OdooError::internal(format!("invalid url {}: {e}", request.url)))?;
                {
                    let mut query = url.query_pairs_mut();
                    for (key, value) in params {
                        query.append_pair(key, &value.to_string());
                    }
                }
                url.to_string()
            }
            _ => request.url.clone(),
        };

        // the headers: the session ones, then the per-request ones
        let mut headers = self.headers.clone();
        if let Some(request_headers) = &request.headers {
            for (name, value) in request_headers {
                headers.insert(name.clone(), value.clone());
            }
        }

        // the cookies: the session jar, then the per-request ones
        let request_cookies = request.cookies.clone().unwrap_or_default();
        let cookie_header = self.cookie_header(&url, &request_cookies);
        if !cookie_header.is_empty() {
            headers.insert("Cookie".to_string(), cookie_header);
        }

        // the body: json > files > data
        let mut content_type = headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("Content-Type"))
            .map(|(_, value)| value.clone());
        let body: Vec<u8> = if let Some(json) = &request.json {
            // `json=json` — requests encodes the payload and sets the type
            let json = serde_json::to_string(&json.to_json())
                .map_err(|e| OdooError::internal(format!("could not encode the json body: {e}")))?;
            content_type.get_or_insert_with(|| "application/json".to_string());
            json.into_bytes()
        } else if let Some(files) = &request.files {
            if files.is_empty() {
                Vec::new()
            } else {
                // the multipart encoding of requests (its own renderer)
                let boundary = format!("boundary_{}", encoding::uuid4_str().replace('-', ""));
                let mut rendered = Vec::new();
                for (name, file) in files {
                    let (filename, content) = file_parts(file)?;
                    rendered.extend_from_slice(
                        format!(
                            "--{boundary}\r\nContent-Disposition: form-data; \
                             name=\"{name}\"; filename=\"{filename}\"\r\n\r\n"
                        )
                        .as_bytes(),
                    );
                    rendered.extend_from_slice(&content);
                    rendered.extend_from_slice(b"\r\n");
                }
                rendered.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
                content_type = Some(format!("multipart/form-data; boundary={boundary}"));
                rendered
            }
        } else if let Some(data) = &request.data {
            match data {
                // a dict is form-encoded like requests does
                Value::Object(pairs) => {
                    let encoded: Vec<(String, String)> = pairs
                        .iter()
                        .map(|(key, value)| (key.clone(), value.to_string()))
                        .collect();
                    content_type
                        .get_or_insert_with(|| "application/x-www-form-urlencoded".to_string());
                    super::url_utils::urlencode(&encoded).into_bytes()
                }
                // a str or bytes is sent as-is
                Value::Str(s) => s.clone().into_bytes(),
                Value::Binary(bytes) => bytes.clone(),
                other => other.to_string().into_bytes(),
            }
        } else {
            Vec::new()
        };
        if let Some(content_type) = content_type {
            headers.insert("Content-Type".to_string(), content_type);
        }

        let prepared = PreparedRequest {
            method: request.method.to_uppercase(),
            url,
            headers,
            body,
            request_cookies,
        };

        let timeout = request.timeout;
        let allow_redirects = request.allow_redirects;
        let real_send = move |prepared: PreparedRequest| -> ResponseFuture {
            Box::pin(async move {
                // `cls._request_handler(s, r, **kw)` — the patched
                // `Session.send` of the Python: the localhost/file allowance
                // and the `BlockedRequest` of BaseCase sit below the mock
                // stack (the `_super_send` delegation).
                crate::common::base_case::BaseCase::_request_handler(prepared, timeout, allow_redirects)
                    .await
            })
        };
        super::mock_client::send(&real_send, prepared).await
    }

    /// The real client (`requests.sessions.Session.send`): a reqwest request
    /// built from the prepared one. (Called below the mock stack — see
    /// [`Opener::real_send`]; `BaseCase::_request_handler` delegates to it.)
    pub(crate) async fn wire_send(prepared: PreparedRequest, timeout: Option<f64>, allow_redirects: bool) -> OdooResult<MockResponse> {
        let client = if allow_redirects { &CLIENT_FOLLOW } else { &CLIENT_NO_REDIRECT };
        let method = reqwest::Method::from_bytes(prepared.method.as_bytes())
            .map_err(|e| OdooError::internal(format!("invalid method {}: {e}", prepared.method)))?;
        let mut request = client.request(method, &prepared.url);
        if let Some(timeout) = timeout {
            request = request.timeout(Duration::from_secs_f64(timeout));
        }
        for (name, value) in &prepared.headers {
            if name.eq_ignore_ascii_case("Content-Length") {
                continue;
            }
            request = request.header(name, value);
        }
        if !prepared.body.is_empty() {
            request = request.body(prepared.body.clone());
        }
        let response = request
            .send()
            .await
            .map_err(|e| OdooError::internal(format!("request to {} failed: {e}", prepared.url)))?;
        let status_code = response.status().as_u16();
        let url = response.url().to_string();
        let headers = response
            .headers()
            .iter()
            .map(|(name, value)| {
                (name.as_str().to_string(), value.to_str().unwrap_or_default().to_string())
            })
            .collect();
        let content = response
            .bytes()
            .await
            .map_err(|e| OdooError::internal(format!("could not read the response body: {e}")))?
            .to_vec();
        Ok(MockResponse { status_code, url, headers, content, request: Some(prepared) })
    }
}

/// Split the `(filename, content)` pair of a `files` entry.
fn file_parts(file: &Value) -> OdooResult<(String, Vec<u8>)> {
    match file {
        Value::Tuple(parts) | Value::Array(parts) => {
            let filename = parts.first().and_then(Value::as_str).unwrap_or_default();
            let content = parts.get(1).map(|content| match content {
                Value::Str(s) => s.clone().into_bytes(),
                Value::Binary(b) => b.clone(),
                other => other.to_string().into_bytes(),
            });
            Ok((filename.to_string(), content.unwrap_or_default()))
        }
        other => Ok((String::new(), other.to_string().into_bytes())),
    }
}

/// The request shape `requests.Session.request(method, url, params=...,
/// data=..., json=..., files=..., timeout=..., headers=..., cookies=...,
/// allow_redirects=...)` carries — the keyword arguments of `url_open`.
#[derive(Clone, Debug, Default)]
pub struct OpenerRequest {
    /// the HTTP method.
    pub method: String,
    /// the url.
    pub url: String,
    /// `params=` — the query parameters.
    pub params: Option<Object>,
    /// `data=` — the form/raw body.
    pub data: Option<Value>,
    /// `json=` — the JSON body.
    pub json: Option<Value>,
    /// `files=` — the multipart files (`name -> (filename, content)`).
    pub files: Option<Object>,
    /// `timeout=`.
    pub timeout: Option<f64>,
    /// `headers=`.
    pub headers: Option<indexmap::IndexMap<String, String>>,
    /// `cookies=`.
    pub cookies: Option<indexmap::IndexMap<String, String>>,
    /// `allow_redirects=`.
    pub allow_redirects: bool,
}

/// `Response` (common.py:2558): the requests response, with the helpers the
/// tests use. Python upgrades the plain `requests.Response` with
/// `res.__class__ = Response`; the port builds this type directly.
#[derive(Clone, Debug)]
pub struct Response {
    /// the wire data (status, url, headers, content, request).
    pub mock: MockResponse,
    /// `self.cookies` — the cookies the server set (from `Set-Cookie`).
    pub cookies: indexmap::IndexMap<String, String>,
}

impl Response {
    /// Build a `Response` around the wire data (the `res.__class__ =
    /// Response` of `Opener.request`).
    pub fn from_mock(mock: MockResponse) -> Response {
        let mut cookies = indexmap::IndexMap::new();
        for (_, value) in &mock.headers {
            if value.is_empty() {
                continue;
            }
            for set_cookie in split_header_values(value) {
                if let Some(cookie) = parse_set_cookie(&set_cookie) {
                    cookies.insert(cookie.0, cookie.1);
                }
            }
        }
        Response { mock, cookies }
    }

    /// `resp.status_code`.
    pub fn status_code(&self) -> u16 {
        self.mock.status_code
    }

    /// `resp.content`.
    pub fn content(&self) -> &[u8] {
        &self.mock.content
    }

    /// `resp.text`.
    pub fn text(&self) -> String {
        self.mock.text()
    }

    /// `resp.json()`.
    pub fn json(&self) -> OdooResult<Value> {
        self.mock.json()
    }

    /// `resp.headers.get(name)` (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.mock.header(name)
    }

    /// `resp.ok`.
    pub fn ok(&self) -> bool {
        self.mock.ok()
    }

    /// `Response.session` (common.py:2559): the session attached to the
    /// response, read from the `session_id` cookie — the one the server set,
    /// or the one we sent — and loaded from the session store
    /// (`session_store().get(session_id, keep_sid=True)`).
    ///
    /// There are three cases: the session exists and was persisted on disk
    /// (the entire session, `is_new` False); the session exists but was not
    /// persisted (an empty session, `is_new` False — adapt your test in this
    /// regard); the session doesn't exist (an empty session, `is_new` True).
    pub fn session(&self) -> odoo_http::session::Session {
        let session_id = self
            .cookies
            .get("session_id")
            .cloned()
            .or_else(|| {
                // `self.request._cookies` — the cookies sent with the request
                self.mock
                    .request
                    .as_ref()
                    .and_then(|request| request.request_cookies.get("session_id"))
                    .cloned()
            })
            .unwrap_or_default();
        odoo_http::session::session_store().get(&session_id, true)
    }

    /// `Response.raise_for_status` (common.py:2584): raise for error
    /// statuses, with the Odoo error page extracted into a note when the
    /// response is an html page. On success, returns self (the Python).
    pub fn raise_for_status(&self) -> OdooResult<&Response> {
        if self.ok() {
            return Ok(self);
        }
        // the requests.HTTPError message
        let reason = http_reason(self.status_code());
        let mut message =
            format!("{} Error: {} for url: {}", self.status_code(), reason, self.mock.url);

        let is_html = self
            .header("content-type")
            .unwrap_or_default()
            .starts_with("text/html");
        let is_website = is_html && self.content().windows(ODOO_GENERATOR.len()).any(|window| window == ODOO_GENERATOR);
        if is_website {
            // The second container in <main> contains the error message
            let text = self.text();
            let (_, _, main) = partition(&text, "<main>");
            let (main, _, _) = partition(main, "</main>");
            let c = "<div class=\"container\">";
            // `main[main.find(c) + len(c):]` — find() == -1 keeps the head
            let start = main.find(c).map_or(0, |found| found + c.len());
            let rest = main.get(start..).unwrap_or_default();
            let (_, _, after) = partition(rest, c);
            let (error, _, _) = partition(after, "</div>");
            // `exc.add_note(shorten(error, 150))`
            message.push('\n');
            message.push_str(&shorten(error, 150));
        } else if is_html {
            // `exc.add_note(shorten(self.text.partition('</h1>')[2], 150))`
            let text = self.text();
            let (_, _, after) = partition(&text, "</h1>");
            message.push('\n');
            message.push_str(&shorten(after, 150));
        } else {
            // `exc.add_note(shorten(self.text, 150))`
            message.push('\n');
            message.push_str(&shorten(&self.text(), 150));
        }
        Err(OdooError::internal(message))
    }
}

/// `str.partition(sep)`.
pub fn partition<'a>(s: &'a str, sep: &'a str) -> (&'a str, &'a str, &'a str) {
    match s.find(sep) {
        Some(found) => (&s[..found], sep, &s[found + sep.len()..]),
        None => (s, "", ""),
    }
}

/// `textwrap.shorten(text, width)` — a single line of at most `width`
/// characters, cut at a word boundary with the ` [...]` placeholder. The
/// whitespace is collapsed first (the Python wraps the text).
pub fn shorten(text: &str, width: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let placeholder = " [...]";
    if collapsed.chars().count() <= width {
        return collapsed;
    }
    let budget = width.saturating_sub(placeholder.len());
    let mut line = String::new();
    for word in collapsed.split(' ') {
        let candidate = if line.is_empty() {
            word.to_string()
        } else {
            format!("{line} {word}")
        };
        if candidate.chars().count() > budget {
            break;
        }
        line = candidate;
    }
    format!("{line}{placeholder}")
}

/// The reason phrases `requests` puts in its HTTPError message for the
/// statuses the server answers with.
fn http_reason(status: u16) -> &'static str {
    match status {
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        410 => "Gone",
        413 => "Payload Too Large",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "<unknown>",
    }
}

/// Split a header value on the commas that separate repeated fields (a
/// `Set-Cookie` header set twice by the server arrives joined).
fn split_header_values(value: &str) -> Vec<&str> {
    value.split(',').map(str::trim).collect()
}

/// The `name=value` head of one `Set-Cookie` field.
fn parse_set_cookie(field: &str) -> Option<(String, String)> {
    let (name, value) = field.split_once('=')?;
    let name = name.trim().to_string();
    if name.is_empty() {
        return None;
    }
    // the attributes (Path=..., Domain=...) follow the first ';'
    let value = value.split(';').next().unwrap_or_default().trim().to_string();
    Some((name, value))
}

/// `Transport` (common.py:2604): the xmlrpc transport of the
/// `xmlrpclib.ServerProxy` instances, flushing and clearing the transaction
/// and allowing all requests around the calls ("see [`Opener`]").
///
/// The port has no xml-rpc client yet (no crate carries the protocol), so
/// [`Transport::request`] is a seam; the Python body it will wrap:
///
/// ```python
/// def request(self, *args, **kwargs):
///     with flushing_cursor(self.cr), self.test_case.allow_requests(all_requests=True):
///         return super().request(*args, **kwargs)
/// ```
pub struct Transport {
    /// `self.test_case` — not stored (see [`Opener`]); `allow_requests` runs
    /// on the case in the port.
    pub cr: odoo::sql_db::Cursor,
}

impl Transport {
    /// `Transport.__init__(self, http_case)`.
    pub fn new(cr: odoo::sql_db::Cursor) -> Transport {
        Transport { cr }
    }

    /// `Transport.request` (common.py:2611): the xml-rpc call.
    pub async fn request(&self, host: &str, handler: &str, request_body: &str) -> OdooResult<Value> {
        let _ = (host, handler, request_body, &self.cr);
        todo!(
            "TODO(port): tests/common.py:2611 needs an xml-rpc client (no crate carries the \
             xmlrpclib protocol; the flushing_cursor/allow_requests wrapper is in the comment)"
        );
    }
}

/// `JsonRpcException` (common.py:2616): raised by
/// `HttpCase.make_jsonrpc_request` when the response contains an error.
#[derive(Debug, Clone)]
pub struct JsonRpcException {
    /// `self.code` — `error.code` of the JSON-RPC error.
    pub code: i64,
    /// the message — `error.data.name` of the JSON-RPC error.
    pub message: String,
}

impl JsonRpcException {
    /// `JsonRpcException(code, message)`.
    pub fn new(code: i64, message: impl Into<String>) -> JsonRpcException {
        JsonRpcException { code, message: message.into() }
    }
}

impl std::fmt::Display for JsonRpcException {
    /// `Exception(message)` — the Python str is the message alone.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for JsonRpcException {}

impl From<JsonRpcException> for OdooError {
    /// the one error type of the port carries the code in the message.
    fn from(exception: JsonRpcException) -> OdooError {
        OdooError::internal(format!("{} (code {})", exception.message, exception.code))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_partition() {
        assert_eq!(
            partition("<main><div/></main>", "<main>"),
            ("", "<main>", "<div/></main>")
        );
        assert_eq!(partition("no marker", "</h1>"), ("no marker", "", ""));
    }

    #[test]
    fn test_shorten() {
        // short texts are kept as-is (whitespace collapsed)
        assert_eq!(shorten("hello world", 150), "hello world");
        // longer texts are cut at a word boundary with the placeholder
        let long = "This is the long error message the server answered with, repeated \
                    over and over again to make sure the width limit is exceeded by far, \
                    with plenty of extra words pushed into the message body so that the \
                    truncation machinery of the note surely kicks in.";
        let short = shorten(long, 150);
        assert!(short.chars().count() <= 150);
        assert!(short.ends_with(" [...]"));
        assert!(short.starts_with("This is"));
    }

    #[test]
    fn test_parse_set_cookie() {
        assert_eq!(
            parse_set_cookie("session_id=abc123; Path=/; Domain=127.0.0.1"),
            Some(("session_id".to_string(), "abc123".to_string()))
        );
        assert_eq!(parse_set_cookie("novalue"), None);
        assert_eq!(parse_set_cookie(""), None);
    }

    #[test]
    fn test_json_rpc_exception() {
        let exception = JsonRpcException::new(200, "MissingError");
        assert_eq!(exception.to_string(), "MissingError");
        assert_eq!(exception.code, 200);
        // the OdooError conversion keeps both pieces
        let error: OdooError = exception.into();
        assert!(error.to_string().contains("MissingError"));
        assert!(error.to_string().contains("(code 200)"));
    }

    #[test]
    fn test_cookie_header_domain_matching() {
        let mut opener = Opener::new(odoo::sql_db::Cursor::null("test_db")).unwrap();
        // the session cookie of authenticate (domain=HOST)
        opener.cookies_set("session_id", "s1", Some("127.0.0.1"), None);
        // a cookie without a domain matches everything
        opener.cookies_set("foo", "bar", None, None);
        let mut request_cookies = indexmap::IndexMap::new();
        request_cookies.insert("session_id".to_string(), "s2".to_string());
        let header = opener.cookie_header("http://127.0.0.1:8069/web", &request_cookies);
        // the request cookie overrides the session one, the other is sent
        assert_eq!(header, "session_id=s2; foo=bar");
        // a foreign domain is not sent
        opener.cookies_set("other", "x", Some("example.com"), None);
        let header = opener.cookie_header("http://127.0.0.1:8069/web", &indexmap::IndexMap::new());
        assert!(header.contains("foo=bar"));
        assert!(header.contains("session_id=s1"));
        assert!(!header.contains("other=x"), "{header}");
    }

    #[test]
    fn test_b64encode_is_the_base64_module() {
        // make_fetch_proxy_response encodes with base64.b64encode
        assert_eq!(encoding::b64encode(b"odoo"), "b2Rvbw==");
    }

    #[test]
    fn test_response_helpers_on_a_plain_response() {
        let response = Response::from_mock(MockResponse {
            status_code: 404,
            url: "http://127.0.0.1:8069/web/login".to_string(),
            headers: indexmap::IndexMap::from_iter([
                ("Content-Type".to_string(), "text/plain".to_string()),
                ("Set-Cookie".to_string(), "session_id=s9; Path=/".to_string()),
            ]),
            content: b"gone".to_vec(),
            request: None,
        });
        assert_eq!(response.status_code(), 404);
        assert!(!response.ok());
        assert_eq!(response.text(), "gone");
        // the Set-Cookie was folded into `resp.cookies`
        assert_eq!(response.cookies.get("session_id").map(String::as_str), Some("s9"));
        // the error note carries the body
        let err = response.raise_for_status().unwrap_err().to_string();
        assert!(
            err.contains("404 Error: Not Found for url: http://127.0.0.1:8069/web/login"),
            "{err}"
        );
        assert!(err.contains("gone"));
    }
}
