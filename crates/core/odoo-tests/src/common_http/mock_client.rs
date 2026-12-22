//! Port of `odoo/tests/common.py` L373-562 (unit: tests-http): `BlockedRequest`
//! and `MockHTTPClient`.
//!
//! Python installs the mock by patching `requests.sessions.Session.send`
//! (`_super_send = requests.Session.send` is the previously active send). The
//! port has no monkeypatching: the active mocks live on a process-global
//! stack ([`MOCK_STACK`]), and the reqwest-based send of the test framework
//! goes through [`MockHTTPClient::send`], which consults the stack from the
//! innermost mock to the outermost and falls back to the real request when
//! none matches — the delegation the Python docstring describes.

use std::sync::{Arc, LazyLock, Mutex};

use odoo::prelude::*;

/// `BlockedRequest` (common.py:373): the exception
/// `BaseCase._request_handler` raises for a request the test did not allow
/// (a subclass of requests' `ConnectionError`).
#[derive(Debug, Clone)]
pub struct BlockedRequest(pub String);

impl std::fmt::Display for BlockedRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for BlockedRequest {}

impl From<BlockedRequest> for OdooError {
    /// The port's error enum has no ConnectionError variant (BlockedRequest
    /// subclasses `requests.exceptions.ConnectionError`): the blocked
    /// requests surface as `Internal` errors carrying the BlockedRequest
    /// message — [`is_blocked_request`] is the `except BlockedRequest` test.
    fn from(blocked: BlockedRequest) -> OdooError {
        OdooError::internal(format!("BlockedRequest: {}", blocked.0))
    }
}

/// The `except BlockedRequest:` test over the port's one error type (the
/// message marker the `From<BlockedRequest>` conversion installs).
pub fn is_blocked_request(err: &OdooError) -> bool {
    err.to_string().starts_with("BlockedRequest:")
}

/// `requests.PreparedRequest`: the outgoing request the mocks match against.
#[derive(Clone, Debug)]
pub struct PreparedRequest {
    /// `req.method`.
    pub method: String,
    /// `req.url`.
    pub url: String,
    /// `req.headers`.
    pub headers: indexmap::IndexMap<String, String>,
    /// `req.body` (already encoded).
    pub body: Vec<u8>,
    /// `req._cookies` — the cookies prepared for the request (read by
    /// `Response.session`).
    pub request_cookies: indexmap::IndexMap<String, String>,
}

impl PreparedRequest {
    /// A `PreparedRequest` from the parts (the `prepare_request` of
    /// `requests`).
    pub fn new(method: impl Into<String>, url: impl Into<String>, headers: indexmap::IndexMap<String, String>, body: Vec<u8>) -> PreparedRequest {
        PreparedRequest {
            method: method.into(),
            url: url.into(),
            headers,
            body,
            request_cookies: indexmap::IndexMap::new(),
        }
    }
}

/// The mocked `requests.Response` the mocks return (`resp = requests.Response()`
/// with `_content` and friends set).
#[derive(Clone, Debug)]
pub struct MockResponse {
    /// `resp.status_code`.
    pub status_code: u16,
    /// `resp.url`.
    pub url: String,
    /// `resp.headers`.
    pub headers: indexmap::IndexMap<String, String>,
    /// `resp.content` (the `resp._content` the Python sets).
    pub content: Vec<u8>,
    /// `resp.request`.
    pub request: Option<PreparedRequest>,
}

impl MockResponse {
    /// `resp.ok` (`status_code < 400`).
    pub fn ok(&self) -> bool {
        self.status_code < 400
    }

    /// `resp.text` (the content decoded as UTF-8 — the mock forces the
    /// `utf-8` encoding for JSON bodies like the Python does).
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.content).into_owned()
    }

    /// `resp.json()`.
    pub fn json(&self) -> OdooResult<Value> {
        let text = self.text();
        let json: serde_json::Value = serde_json::from_str(&text)
            .map_err(|e| OdooError::internal(format!("Could not parse the mock response as JSON: {e}")))?;
        Ok(Value::from_json(json))
    }

    /// `resp.headers.get(name)` (case-insensitive like requests'
    /// `CaseInsensitiveDict`).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// The lenient URL split of `urllib3.util.parse_url`: the components the mock
/// matching compares (`_request_matches`). The original string is kept for
/// the repr (`self.url.url`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseUrl {
    /// the original string (`parse_url(...).url`).
    pub url: String,
    /// `parse_url(...).scheme` (empty when absent).
    pub scheme: String,
    /// `parse_url(...).host` (empty when absent).
    pub host: String,
    /// `parse_url(...).port` (None when absent).
    pub port: Option<u16>,
    /// `parse_url(...).path` (empty when absent).
    pub path: String,
    /// `parse_url(...).query` (empty when absent).
    pub query: String,
}

impl std::fmt::Display for ParseUrl {
    /// the string the Python repr interpolates (`self.url.url`).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.url)
    }
}

/// `urllib3.util.parse_url(url)` — the lenient split the mock constructor
/// uses (`scheme://[auth@]host[:port][/path][?query][#fragment]`). Contrary
/// to a URL parser nothing is normalized.
pub fn parse_url(url: &str) -> ParseUrl {
    let mut parsed = ParseUrl {
        url: url.to_string(),
        scheme: String::new(),
        host: String::new(),
        port: None,
        path: String::new(),
        query: String::new(),
    };
    let mut rest = url;
    if let Some(hash) = rest.find('#') {
        rest = &rest[..hash]; // the fragment is not matched
    }
    if let Some((scheme, after)) = rest.split_once("://") {
        // a valid scheme shape (like urllib3's)
        let mut chars = scheme.chars();
        let valid = match chars.next() {
            Some(c) if c.is_ascii_alphabetic() => {
                chars.all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
            }
            _ => false,
        };
        if valid {
            parsed.scheme = scheme.to_string();
            rest = after;
        }
    }
    // the query splits off the end
    if let Some(question) = rest.find('?') {
        parsed.query = rest[question + 1..].to_string();
        rest = &rest[..question];
    }
    // the authority only runs until the first '/'
    let authority = match rest.find('/') {
        Some(slash) => {
            parsed.path = rest[slash..].to_string();
            &rest[..slash]
        }
        None => rest,
    };
    // `[userinfo@]host[:port]` — IPv6 hosts keep their brackets.
    let host_port = match authority.rfind('@') {
        Some(at) => &authority[at + 1..],
        None => authority,
    };
    if host_port.starts_with('[') {
        if let Some(end) = host_port.find(']') {
            parsed.host = host_port[1..end].to_string();
            parsed.port = host_port[end + 1..].strip_prefix(':').and_then(|p| p.parse().ok());
        } else {
            parsed.host = host_port.to_string();
        }
    } else {
        // the last ':' separates the port from the host
        match host_port.rsplit_once(':') {
            Some((host, port)) if port.parse::<u16>().is_ok() => {
                parsed.host = host.to_string();
                parsed.port = port.parse().ok();
            }
            _ => parsed.host = host_port.to_string(),
        }
    }
    parsed
}

/// `typing.Callable[[PreparedRequest], bool]` — the custom predicate.
pub type Matcher = Box<dyn Fn(&PreparedRequest) -> bool + Send + Sync>;
/// `int | Callable[[PreparedRequest], int]` (the callable form).
pub type StatusFn = Box<dyn Fn(&PreparedRequest) -> u16 + Send + Sync>;
/// `dict | Callable[[PreparedRequest], dict]` (the callable form).
pub type JsonFn = Box<dyn Fn(&PreparedRequest) -> Value + Send + Sync>;
/// `bytes | str | Callable[[PreparedRequest], bytes | str]` (the callable
/// form).
pub type BodyFn = Box<dyn Fn(&PreparedRequest) -> BodyValue + Send + Sync>;
/// `dict | Callable[[PreparedRequest], dict]` (the callable form).
pub type HeadersFn = Box<dyn Fn(&PreparedRequest) -> indexmap::IndexMap<String, String> + Send + Sync>;
/// `Callable[[PreparedRequest], None]`.
pub type SideEffect = Box<dyn Fn(&PreparedRequest) + Send + Sync>;

/// The body the mock returns: a string (encoded UTF-8 like the Python's
/// `return_body.encode()`) or raw bytes.
#[derive(Clone, Debug)]
pub enum BodyValue {
    /// a `str`.
    Str(String),
    /// `bytes`.
    Bytes(Vec<u8>),
}

impl BodyValue {
    /// the encoded content (`return_body.encode() if isinstance(str) else
    /// return_body or b''`).
    fn into_content(self) -> Vec<u8> {
        match self {
            BodyValue::Str(s) => s.into_bytes(),
            BodyValue::Bytes(b) => b,
        }
    }
}

/// `MockHTTPClient.__init__` argument shapes: each `return_*` accepts a
/// constant or a callable of the request.
pub enum StatusCtor {
    /// an `int`.
    Constant(u16),
    /// a `Callable[[PreparedRequest], int]`.
    Fn(Box<dyn Fn(&PreparedRequest) -> u16 + Send + Sync>),
}

/// `return_json`: the constant or callable form.
pub enum JsonCtor {
    /// a `dict`.
    Constant(Value),
    /// a `Callable[[PreparedRequest], dict]`.
    Fn(Box<dyn Fn(&PreparedRequest) -> Value + Send + Sync>),
}

/// `return_body`: the constant or callable form.
pub enum BodyCtor {
    /// a `str`.
    Str(String),
    /// `bytes`.
    Bytes(Vec<u8>),
    /// a `Callable[[PreparedRequest], bytes | str]`.
    Fn(Box<dyn Fn(&PreparedRequest) -> BodyValue + Send + Sync>),
}

/// `return_headers`: the constant or callable form.
pub enum HeadersCtor {
    /// a `dict`.
    Constant(indexmap::IndexMap<String, String>),
    /// a `Callable[[PreparedRequest], dict]`.
    Fn(Box<dyn Fn(&PreparedRequest) -> indexmap::IndexMap<String, String> + Send + Sync>),
}

/// `MockHTTPClient` (common.py:380): mock the outgoing requests and return a
/// fake response. Each outgoing request is checked against the match
/// criteria; a match is recorded in `calls`, the optional `side_effect` runs
/// and a mocked response is returned. A non-matching request is delegated to
/// the previously active send (the real client, or an outer mock when
/// nested), so multiple instances can be composed.
///
/// The `with` form is [`MockHTTPClient::enter`] (returning a guard whose drop
/// is the `__exit__`); the mocks are composed by nesting the enter/exit
/// pairs, like the Python `with` blocks.
pub struct MockHTTPClient {
    /// `self.url` — limits which requests the mock catches; anything omitted
    /// is "don't care".
    pub url: Option<ParseUrl>,
    /// `self.method` — the HTTP method (upper-cased, case-insensitive).
    pub method: Option<String>,
    /// `self.matcher` — a custom predicate beyond method/URL.
    pub matcher: Option<Matcher>,
    /// `self.return_status` (the constant wrapped in a closure).
    return_status: StatusFn,
    /// `self.return_json` (None when the body comes from `return_body`).
    return_json: Option<JsonFn>,
    /// `self.return_body`.
    return_body: BodyFn,
    /// `self.return_headers`.
    return_headers: HeadersFn,
    /// `self.side_effect`.
    pub side_effect: Option<SideEffect>,
    /// `self.calls` — the matched requests, in order.
    pub calls: Mutex<Vec<PreparedRequest>>,
}

impl MockHTTPClient {
    /// `MockHTTPClient.__init__` (common.py:451).
    pub fn new(
        url: Option<&str>,
        method: Option<&str>,
        matcher: Option<Matcher>,
        return_status: StatusCtor,
        return_json: Option<JsonCtor>,
        return_body: Option<BodyCtor>,
        return_headers: Option<HeadersCtor>,
        side_effect: Option<SideEffect>,
    ) -> OdooResult<MockHTTPClient> {
        let url = match url {
            Some(url) => {
                let parsed = parse_url(url);
                // `if url and not self.url.host: raise ValueError(...)`
                if parsed.host.is_empty() {
                    return Err(OdooError::internal(format!("URL '{url}' is not valid: missing host")));
                }
                Some(parsed)
            }
            None => None,
        };
        // `self.method = method.upper() if method else None`
        let method = method.map(|method| method.to_uppercase());

        let return_status: StatusFn = match return_status {
            StatusCtor::Constant(status) => Box::new(move |_req| status),
            StatusCtor::Fn(f) => Box::new(f),
        };

        // `if callable(return_json): ... elif return_json is not None: ...`
        let return_json: Option<JsonFn> = return_json.map(|ctor| match ctor {
            JsonCtor::Constant(json) => {
                Box::new(move |_req: &PreparedRequest| json.clone()) as JsonFn
            }
            JsonCtor::Fn(f) => Box::new(f),
        });
        // `if self.return_json is not None and return_body is not None: raise`
        if return_json.is_some() && return_body.is_some() {
            return Err(OdooError::internal("Cannot specify both return_json and return_body"));
        }
        let return_body: BodyFn = match return_body {
            None => Box::new(|_req| BodyValue::Bytes(Vec::new())),
            Some(BodyCtor::Str(body)) => Box::new(move |_req| BodyValue::Str(body.clone())),
            Some(BodyCtor::Bytes(body)) => Box::new(move |_req| BodyValue::Bytes(body.clone())),
            Some(BodyCtor::Fn(f)) => Box::new(f),
        };
        let return_headers: HeadersFn = match return_headers {
            None => Box::new(|_req| indexmap::IndexMap::new()),
            // `lambda _req: return_headers or {}` — a falsy dict becomes the
            // empty one.
            Some(HeadersCtor::Constant(headers)) => Box::new(move |_req| headers.clone()),
            Some(HeadersCtor::Fn(f)) => Box::new(f),
        };

        Ok(MockHTTPClient {
            url,
            method,
            matcher,
            return_status,
            return_json,
            return_body,
            return_headers,
            side_effect,
            calls: Mutex::new(Vec::new()),
        })
    }

    /// `MockHTTPClient._request_matches` (common.py:484): the method must be
    /// equal (case-insensitive), every present component of the mock URL must
    /// equal the request's, and the matcher must pass.
    pub fn _request_matches(&self, req: &PreparedRequest) -> bool {
        if let Some(method) = &self.method {
            // `self.method != req.method.upper()`
            if method.as_str() != req.method.to_uppercase() {
                return false;
            }
        }
        if let Some(url) = &self.url {
            if !req.url.is_empty() {
                let request_url = parse_url(&req.url);
                let differs = [
                    !url.scheme.is_empty() && url.scheme != request_url.scheme,
                    !url.host.is_empty() && url.host != request_url.host,
                    url.port.is_some() && url.port != request_url.port,
                    !url.path.is_empty() && url.path != request_url.path,
                    !url.query.is_empty() && url.query != request_url.query,
                ];
                if differs.into_iter().any(|differs| differs) {
                    return false;
                }
            }
        }
        // `self.matcher is None or self.matcher(req)`
        match &self.matcher {
            None => true,
            Some(matcher) => matcher(req),
        }
    }

    /// `MockHTTPClient.__enter__` (common.py:499): reset `calls` and install
    /// the mock (the Python patches `Session.send`). The returned guard pops
    /// the mock on drop (the `__exit__`, which never suppresses exceptions).
    pub fn enter(self: &Arc<Self>) -> MockGuard {
        self.calls.lock().unwrap_or_else(|p| p.into_inner()).clear();
        MOCK_STACK
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(Arc::clone(self));
        MockGuard { client: Arc::clone(self) }
    }

    /// `MockHTTPClient.__exit__` — remove the mock from the active stack
    /// (`self.patcher.stop(); self.super_send = None`) and return `False`
    /// (exceptions propagate).
    pub fn exit(self: &Arc<Self>) -> bool {
        let mut stack = MOCK_STACK.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(position) = stack.iter().rposition(|mock| Arc::ptr_eq(mock, self)) {
            stack.remove(position);
        }
        false
    }

    /// The matched-request path of the patched `send` (the body after
    /// `_request_matches` in the Python closure).
    fn handle(&self, req: PreparedRequest) -> OdooResult<MockResponse> {
        self.calls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(req.clone());
        // `if self.side_effect: self.side_effect(req)`
        if let Some(side_effect) = &self.side_effect {
            side_effect(&req);
        }

        let mut headers = (self.return_headers)(&req);
        let content = if let Some(return_json) = &self.return_json {
            // `resp.headers.setdefault('Content-Type', 'application/json')`
            let has_content_type = headers
                .keys()
                .any(|key| key.eq_ignore_ascii_case("Content-Type"));
            if !has_content_type {
                headers.insert("Content-Type".to_string(), "application/json".to_string());
            }
            // `resp._content = json.dumps(self.return_json(req),
            // ensure_ascii=False).encode()`
            let json = return_json(&req);
            serde_json::to_string(&json.to_json())
                .map(String::into_bytes)
                .map_err(|e| OdooError::internal(format!("Could not serialise the mock response: {e}")))?
        } else {
            (self.return_body)(&req).into_content()
        };

        Ok(MockResponse {
            status_code: (self.return_status)(&req),
            // `resp.url = req.url or ''`
            url: req.url.clone(),
            headers,
            content,
            request: Some(req),
        })
    }

    /// `MockHTTPClient.__repr__` (common.py:535): Python applies `str(...)`
    /// before `!r` on method, so the absent method renders as the quoted
    /// string `'None'`, while the url renders bare `None`.
    pub fn py_repr(&self) -> String {
        let calls = self.calls.lock().unwrap_or_else(|p| p.into_inner()).len();
        let quoted = |s: &str| format!("'{s}'");
        let method = quoted(self.method.as_deref().unwrap_or("None"));
        let url = match &self.url {
            Some(url) => quoted(&url.to_string()),
            None => "None".to_string(),
        };
        let matcher = if self.matcher.is_some() { quoted("set") } else { "None".to_string() };
        let side_effect = if self.side_effect.is_some() { quoted("set") } else { "None".to_string() };
        let body = quoted(if self.return_json.is_some() { "json" } else { "body" });
        format!(
            "MockHTTPClient(method={method}, url={url}, matcher={matcher}, \
             side_effect={side_effect}, body={body}, calls={calls})"
        )
    }

    /// `MockHTTPClient.assert_called` (common.py:546).
    pub fn assert_called(&self, n_times: Option<usize>) -> OdooResult<()> {
        let calls = self.calls.lock().unwrap_or_else(|p| p.into_inner()).len();
        if n_times == Some(0) {
            if calls != 0 {
                return Err(OdooError::validation(format!("Expected 0 calls. Called {calls} times.")));
            }
            return Ok(());
        }
        if calls == 0 {
            return Err(OdooError::validation(
                "Expected to have been called at least once. No calls were made.",
            ));
        }
        if let Some(n_times) = n_times {
            if calls != n_times {
                return Err(OdooError::validation(format!(
                    "Expected {n_times} calls. Called {calls} times."
                )));
            }
        }
        Ok(())
    }

    /// `MockHTTPClient.assert_called_once` (common.py:558).
    pub fn assert_called_once(&self) -> OdooResult<()> {
        self.assert_called(Some(1))
    }

    /// `MockHTTPClient.assert_not_called` (common.py:561).
    pub fn assert_not_called(&self) -> OdooResult<()> {
        self.assert_called(Some(0))
    }
}

impl std::fmt::Display for MockHTTPClient {
    /// the Python `__repr__`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.py_repr())
    }
}

impl std::fmt::Debug for MockHTTPClient {
    /// the repr (the boxed closures have no derived Debug; the Python object
    /// prints the same repr).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.py_repr())
    }
}

/// The `send` closure of `__enter__` (common.py:503), installed over
/// `requests.sessions.Session.send`: consult the active mocks from the
/// innermost to the outermost; a match records the request, runs the side
/// effect and answers with the mocked response, a miss is delegated to the
/// previously active send (the real client when none is left). This is what
/// the port's reqwest-based sends call (see `opener::Opener::real_send`).
pub async fn send(
    real_send: &(dyn Fn(PreparedRequest) -> crate::common_http::opener::ResponseFuture + Send + Sync),
    req: PreparedRequest,
) -> OdooResult<MockResponse> {
    let active: Vec<Arc<MockHTTPClient>> = {
        let stack = MOCK_STACK.lock().unwrap_or_else(|p| p.into_inner());
        stack.iter().rev().cloned().collect()
    };
    for mock in active {
        if mock._request_matches(&req) {
            return mock.handle(req);
        }
    }
    // `return self.super_send(session, req, **kw)` — the previously active
    // send (the real client when no mock is left).
    real_send(req).await
}

/// The previously active sends: `self.super_send` of the Python is the entry
/// below the mock on this stack.
static MOCK_STACK: LazyLock<Mutex<Vec<Arc<MockHTTPClient>>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

/// The `with MockHTTPClient(...) as m:` guard: pops the mock when dropped
/// (`__exit__`).
pub struct MockGuard {
    client: Arc<MockHTTPClient>,
}

impl std::ops::Deref for MockGuard {
    type Target = MockHTTPClient;

    fn deref(&self) -> &MockHTTPClient {
        &self.client
    }
}

impl Drop for MockGuard {
    fn drop(&mut self) {
        self.client.exit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn request(method: &str, url: &str) -> PreparedRequest {
        PreparedRequest::new(method, url, indexmap::IndexMap::new(), Vec::new())
    }

    /// The real send the tests pass: it must never run when a mock matches.
    fn failing_real_send() -> impl Fn(PreparedRequest) -> crate::common_http::opener::ResponseFuture {
        |_req: PreparedRequest| -> crate::common_http::opener::ResponseFuture {
            Box::pin(async { Err(OdooError::internal("the real send must not run")) })
        }
    }

    /// A client with only the plain arguments.
    fn plain(url: Option<&str>) -> Arc<MockHTTPClient> {
        Arc::new(
            MockHTTPClient::new(url, None, None, StatusCtor::Constant(200), None, None, None, None)
                .expect("a valid mock"),
        )
    }

    #[test]
    fn test_parse_url_components() {
        let parsed = parse_url("https://api.example.com/v1/items?limit=2");
        assert_eq!(parsed.scheme, "https");
        assert_eq!(parsed.host, "api.example.com");
        assert_eq!(parsed.port, None);
        assert_eq!(parsed.path, "/v1/items");
        assert_eq!(parsed.query, "limit=2");

        // a scheme-less url still has a host (urllib3's leniency)
        let parsed = parse_url("example.com/v1/items");
        assert!(parsed.scheme.is_empty());
        assert_eq!(parsed.host, "example.com");
        assert_eq!(parsed.path, "/v1/items");

        // a default port and a userinfo
        let parsed = parse_url("http://user@127.0.0.1:8069/odoo");
        assert_eq!(parsed.host, "127.0.0.1");
        assert_eq!(parsed.port, Some(8069));
        assert_eq!(parsed.path, "/odoo");
    }

    #[test]
    fn test_new_validations() {
        // `if url and not self.url.host: raise ValueError(...)`
        let err = MockHTTPClient::new(
            Some("/only/a/path"),
            None,
            None,
            StatusCtor::Constant(200),
            None,
            None,
            None,
            None,
        )
        .unwrap_err();
        assert!(err.to_string().contains("URL '/only/a/path' is not valid: missing host"));

        // `Cannot specify both return_json and return_body`
        let err = MockHTTPClient::new(
            None,
            None,
            None,
            StatusCtor::Constant(200),
            Some(JsonCtor::Constant(v!({"ok": true}))),
            Some(BodyCtor::Str("body".to_string())),
            None,
            None,
        )
        .unwrap_err();
        assert!(err.to_string().contains("Cannot specify both return_json and return_body"));

        // the method is upper-cased
        let mock = MockHTTPClient::new(
            None,
            Some("post"),
            None,
            StatusCtor::Constant(200),
            None,
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(mock.method.as_deref(), Some("POST"));
    }

    #[test]
    fn test_request_matches() {
        let mock = plain(Some("https://api.example.com/v1/items"));
        // the whole url matches
        assert!(mock._request_matches(&request("GET", "https://api.example.com/v1/items")));
        // the mock has no query, so a query on the request is don't-care
        assert!(mock._request_matches(&request(
            "GET",
            "https://api.example.com/v1/items?limit=2"
        )));
        // a different path does not match
        assert!(!mock._request_matches(&request(
            "GET",
            "https://api.example.com/v1/other"
        )));

        // with a query, the request's query must match
        let mock = plain(Some("https://api.example.com/v1/items?limit=2"));
        assert!(mock._request_matches(&request(
            "GET",
            "https://api.example.com/v1/items?limit=2"
        )));
        assert!(!mock._request_matches(&request(
            "GET",
            "https://api.example.com/v1/items?limit=3"
        )));

        // no url at all: only the method filters
        let mock = Arc::new(
            MockHTTPClient::new(
                None,
                Some("GET"),
                None,
                StatusCtor::Constant(200),
                None,
                None,
                None,
                None,
            )
            .unwrap(),
        );
        assert!(mock._request_matches(&request("get", "https://any.example.com/")));
        assert!(!mock._request_matches(&request("POST", "https://any.example.com/")));

        // the matcher runs last
        let mock = Arc::new(
            MockHTTPClient::new(
                None,
                None,
                Some(Box::new(|req: &PreparedRequest| req.url.contains("allowed"))),
                StatusCtor::Constant(200),
                None,
                None,
                None,
                None,
            )
            .unwrap(),
        );
        assert!(mock._request_matches(&request("GET", "https://h/allowed")));
        assert!(!mock._request_matches(&request("GET", "https://h/denied")));
    }

    #[tokio::test]
    async fn test_enter_records_and_answers() {
        let mock = Arc::new(
            MockHTTPClient::new(
                Some("https://auth.example.com/token"),
                None,
                None,
                StatusCtor::Constant(201),
                Some(JsonCtor::Constant(v!({"token": "super-secure-token"}))),
                None,
                None,
                None,
            )
            .unwrap(),
        );
        {
            let _guard = mock.enter();
            let response = send(
                &failing_real_send(),
                request("GET", "https://auth.example.com/token"),
            )
            .await
            .unwrap();
            assert_eq!(response.status_code, 201);
            assert!(response.ok());
            // `Content-Type` defaults to application/json
            assert_eq!(response.header("Content-Type"), Some("application/json"));
            assert_eq!(
                response.json().unwrap().str("token").unwrap(),
                "super-secure-token"
            );
            // the request is recorded
            assert_eq!(mock.calls.lock().unwrap().len(), 1);
            assert!(mock.assert_called_once().is_ok());
            assert!(mock.assert_not_called().is_err());
        }
        // after exit the calls survive (only `enter` resets them)
        assert_eq!(mock.calls.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn test_side_effect_and_return_body() {
        static EFFECTS: AtomicUsize = AtomicUsize::new(0);
        let mock = Arc::new(
            MockHTTPClient::new(
                Some("https://api.example.com"),
                Some("post"),
                None,
                StatusCtor::Fn(Box::new(|_req| 204)),
                None,
                Some(BodyCtor::Fn(Box::new(|req| {
                    BodyValue::Str(format!("called {}", req.url))
                }))),
                None,
                Some(Box::new(|_req| {
                    EFFECTS.fetch_add(1, Ordering::SeqCst);
                })),
            )
            .unwrap(),
        );
        let _guard = mock.enter();
        let response = send(
            &failing_real_send(),
            request("POST", "https://api.example.com/run"),
        )
        .await
        .unwrap();
        // the status came from the callable, the body from return_body
        assert_eq!(response.status_code, 204);
        assert_eq!(response.text(), "called https://api.example.com/run");
        assert_eq!(EFFECTS.load(Ordering::SeqCst), 1);
        // bytes bodies are kept as-is
        let bytes_mock = Arc::new(
            MockHTTPClient::new(
                None,
                None,
                None,
                StatusCtor::Constant(200),
                None,
                Some(BodyCtor::Bytes(vec![1, 2, 3])),
                None,
                None,
            )
            .unwrap(),
        );
        let _bytes_guard = bytes_mock.enter();
        let response = send(&failing_real_send(), request("GET", "https://x/"))
            .await
            .unwrap();
        assert_eq!(response.content, vec![1, 2, 3]);
    }

    #[tokio::test]
    async fn test_nested_mocks_delegate_to_the_outer_one() {
        // the outer mock is broader, the inner stricter: the inner one
        // answers its urls, everything else falls through to the outer one.
        let outer = Arc::new(
            MockHTTPClient::new(
                Some("https://api.example.com"),
                None,
                None,
                StatusCtor::Constant(500),
                None,
                Some(BodyCtor::Str("outer".to_string())),
                None,
                None,
            )
            .unwrap(),
        );
        let inner = Arc::new(
            MockHTTPClient::new(
                Some("https://api.example.com/special"),
                None,
                None,
                StatusCtor::Constant(200),
                None,
                Some(BodyCtor::Str("inner".to_string())),
                None,
                None,
            )
            .unwrap(),
        );
        let _outer_guard = outer.enter();
        {
            let _inner_guard = inner.enter();
            // the inner mock matches first (it is the innermost)
            let response = send(
                &failing_real_send(),
                request("GET", "https://api.example.com/special"),
            )
            .await
            .unwrap();
            assert_eq!(response.text(), "inner");
            assert!(outer.calls.lock().unwrap().is_empty(), "the outer mock is not consulted");
            // the strict mock misses, the request is delegated to the outer
            let response = send(
                &failing_real_send(),
                request("GET", "https://api.example.com/other"),
            )
            .await
            .unwrap();
            assert_eq!(response.text(), "outer");
            assert_eq!(outer.calls.lock().unwrap().len(), 1);
        }
        // after the inner exit, the outer answers everything again
        let response = send(
            &failing_real_send(),
            request("GET", "https://api.example.com/special"),
        )
        .await
        .unwrap();
        assert_eq!(response.text(), "outer");
    }

    #[test]
    fn test_assert_called_messages() {
        let mock = plain(None);
        // no calls at all
        assert!(mock.assert_not_called().is_ok());
        let err = mock.assert_called(None).unwrap_err();
        assert!(
            err.to_string()
                .contains("Expected to have been called at least once. No calls were made.")
        );
        // with one recorded call
        mock.calls.lock().unwrap().push(request("GET", "https://x/"));
        assert!(mock.assert_called_once().is_ok());
        assert!(mock.assert_called(Some(1)).is_ok());
        assert!(mock.assert_called(None).is_ok());
        let err = mock.assert_not_called().unwrap_err();
        assert!(err.to_string().contains("Expected 0 calls. Called 1 times."));
        let err = mock.assert_called(Some(2)).unwrap_err();
        assert!(err.to_string().contains("Expected 2 calls. Called 1 times."));
    }

    #[test]
    fn test_repr_shape() {
        let plain_mock = plain(Some("https://api.example.com/v1"));
        assert_eq!(
            plain_mock.py_repr(),
            "MockHTTPClient(method='None', url='https://api.example.com/v1', matcher=None, \
             side_effect=None, body='body', calls=0)"
        );
        let json_mock = Arc::new(
            MockHTTPClient::new(
                None,
                Some("GET"),
                Some(Box::new(|_req: &PreparedRequest| true)),
                StatusCtor::Constant(200),
                Some(JsonCtor::Constant(v!({}))),
                None,
                None,
                Some(Box::new(|_req: &PreparedRequest| ())),
            )
            .unwrap(),
        );
        assert_eq!(
            json_mock.py_repr(),
            "MockHTTPClient(method='GET', url=None, matcher='set', side_effect='set', \
             body='json', calls=0)"
        );
    }
}
