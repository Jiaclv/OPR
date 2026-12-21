//! Port of `odoo/http/server_log.py` (unit: http-dispatch).
//!
//! The Python file logs one line per HTTP request in the Apache combined-ish
//! format of `_HTTP_FORMAT`, reading per-request counters and markers that
//! live on `threading.current_thread()` (`query_count`, `query_time`,
//! `perf_t0`, `cursor_mode`, `rpc_model_method`, `req_ident`). The port has no
//! thread globals (docs/HTTP_DESIGN.md §2): the counters live in a task-local
//! ([`THREAD_INFO`]) entered by the server around a request with
//! [`scope_thread_info`], updated through the accessors
//! ([`add_query_time`], [`set_cursor_mode`], [`set_rpc_model_method`],
//! [`set_req_ident`]) — the counterparts of the writes at sql_db.py:435,
//! router.py:421/430/434/542 and service/model.py:104 (see the status file
//! for the wiring points).
//!
//! The port cannot attach a `colored_message` extra to a `log` record (the
//! `log` crate carries only the message): [`http_log`] computes the colored
//! variant exactly like the Python does (and the color helpers are
//! unit-tested) but emits the uncolored message only — see the status file.

use std::cell::RefCell;
use std::future::Future;

use odoo::prelude::*;
use odoo::logging::{BOLD_SEQ, CYAN, DEFAULT, GREEN, MAGENTA, PID_COLORS, RED, RESET_SEQ, YELLOW};
use odoo_tools::misc::real_time;

use crate::facade::{DEFAULT_MAX_CONTENT_LENGTH, MAX_FORM_SIZE};

/// The format of the log line (`_HTTP_FORMAT`):
///
/// ```text
/// %(remote_addr)s %(ident)s %(http_auth)s [%(date)s] "%(http_request_line)s"
/// %(http_response_status)s %(http_response_body)s %(query_count)s
/// %(query_time)s %(remaining_time)s %(cursor_mode)s
/// ```
const _HTTP_FORMAT: &str = "{remote_addr} {ident} {http_auth} [{date}] \"{http_request_line}\" \
{http_response_status} {http_response_body} {query_count} {query_time} {remaining_time} {cursor_mode}";

/// `_HTTP_FORMAT + "\n%(http_headers)s"` — appended when the headers are
/// logged (the `odoo.http.server.headers` logger is enabled for DEBUG).
const _HTTP_FORMAT_HEADERS_SUFFIX: &str = "\n{http_headers}";

/// The Python `_logger = logging.getLogger('odoo.http.server')`.
const _LOGGER_NAME: &str = "odoo.http.server";

/// `_logger_headers = _logger.getChild('headers')` — its level (WARNING,
/// "disabled by default") comes from the log configuration
/// (`odoo.http.server.headers:WARNING` in `DEFAULT_LOG_CONFIGURATION`), the
/// `log` crate filter replacing the Python `setLevel`.
const _LOGGER_HEADERS_NAME: &str = "odoo.http.server.headers";

/// The values the format placeholders are substituted with
/// (`_HTTP_EXTRA` + the updates `http_log` applies). The numeric fields stay
/// typed: the color functions test them against their thresholds, and the
/// uncolored formatting is Python's `str()` of the rounded floats.
#[derive(Clone, Debug)]
pub struct HttpExtra {
    /// `-` or the client address.
    remote_addr: String,
    /// `-` or `S/<session id prefix>` / `B/<token prefix>`.
    ident: String,
    /// `-` (unused).
    http_auth: String,
    /// The date of the response (`format_date_time(now)`), or the fallback
    /// `30/Feb/1970 00:00:00`.
    date: String,
    /// `method target HTTP/version`, with the `#rpc` suffix of the RPC layer.
    http_request_line: String,
    /// `-` or the response status as a string.
    http_response_status: String,
    /// `-`, the Content-Length as a string, `0`, or `stream`.
    http_response_body: String,
    query_count: u64,
    query_time: f64,
    remaining_time: f64,
    /// `-` or `ro` / `rw` / `ro->rw`.
    cursor_mode: String,
    /// The request or response headers, when there are some (Python: a list
    /// of `(name, value)` pairs, `()` otherwise).
    http_headers: Option<Vec<(String, String)>>,
}

impl HttpExtra {
    /// `dict(_HTTP_EXTRA)`: the fallback values of the placeholders.
    fn defaults() -> HttpExtra {
        HttpExtra {
            remote_addr: "-".into(),
            ident: "-".into(),
            http_auth: "-".into(),
            date: "30/Feb/1970 00:00:00".into(),
            http_request_line: "- - HTTP/?".into(),
            http_response_status: "-".into(),
            http_response_body: "-".into(),
            query_count: 0,
            query_time: 0.0,
            remaining_time: 0.0,
            cursor_mode: "-".into(),
            http_headers: None,
        }
    }

    /// `kwargs.get('extra', {})` overrides (`extra.update(...)` of the Python
    /// `http_log`): the call sites (`server.py:_log`, `paper_muncher.py`) set
    /// `remote_addr`, `http_response_body` and `http_headers`. The
    /// `http_headers` value is the stand-in of the h11 header list: a null or
    /// an empty list clears it, an object or a list of pairs fills it.
    fn apply_overrides(&mut self, extra: &Object) {
        for (key, value) in extra {
            match key.as_str() {
                "remote_addr" => self.remote_addr = value.to_string(),
                "ident" => self.ident = value.to_string(),
                "http_auth" => self.http_auth = value.to_string(),
                "date" => self.date = value.to_string(),
                "http_request_line" => self.http_request_line = value.to_string(),
                "http_response_status" => self.http_response_status = value.to_string(),
                "http_response_body" => self.http_response_body = value.to_string(),
                "query_count" => self.query_count = value.to_i64().unwrap_or(0).max(0) as u64,
                "query_time" => self.query_time = value.to_f64().unwrap_or(0.0),
                "remaining_time" => self.remaining_time = value.to_f64().unwrap_or(0.0),
                "cursor_mode" => self.cursor_mode = value.to_string(),
                "http_headers" => self.http_headers = header_list(value),
                _ => {} // Python keeps unknown keys in extra; none is formatted
            }
        }
    }
}

/// The `http_headers` stand-in of an override value (`None` when cleared).
fn header_list(value: &Value) -> Option<Vec<(String, String)>> {
    match value {
        Value::Null => None,
        Value::Array(items) | Value::Tuple(items) if items.is_empty() => None,
        Value::Object(object) => Some(
            object
                .iter()
                .map(|(name, value)| (name.clone(), value.to_string()))
                .collect(),
        ),
        Value::Array(items) => Some(
            items
                .iter()
                .filter_map(|item| item.as_array())
                .filter_map(|pair| match pair.as_slice() {
                    [name, value] => Some((name.to_string(), value.to_string())),
                    _ => None,
                })
                .collect(),
        ),
        _ => None,
    }
}

/// The responses that never have a body and need no Content-Length header
/// (`_NO_BODY_STATUS`).
const _NO_BODY_STATUS: [u16; 7] = [100, 101, 102, 103, 204, 205, 304];

// ---------------------------------------------------------------------------
// The thread attributes of the Python code, as a task-local
// ---------------------------------------------------------------------------

/// The counters and markers the Python code keeps on
/// `threading.current_thread()` (`server_log.py:67-97`, written by
/// sql_db.py:435, router.py:421/430/434/542 and service/model.py:104).
#[derive(Clone, Debug)]
pub struct ThreadInfo {
    /// `current_thread.query_count`: the number of SQL queries of the request.
    pub query_count: u64,
    /// `current_thread.query_time`: the time spent in SQL queries (seconds).
    pub query_time: f64,
    /// `current_thread.perf_t0`: the `real_time()` the request started at.
    pub perf_t0: f64,
    /// `current_thread.cursor_mode`: `ro`, `rw` or `ro->rw`.
    pub cursor_mode: Option<String>,
    /// `current_thread.rpc_model_method`: `model.method`, set by the RPC layer.
    pub rpc_model_method: Option<String>,
    /// `current_thread.req_ident`: `(ident_type, ident)` of the session.
    pub req_ident: Option<(String, String)>,
}

impl ThreadInfo {
    /// The zeroed info a request starts with (the state `reset_thread_info()`
    /// leaves the thread in).
    pub fn new() -> ThreadInfo {
        ThreadInfo {
            query_count: 0,
            query_time: 0.0,
            perf_t0: real_time(),
            cursor_mode: None,
            rpc_model_method: None,
            req_ident: None,
        }
    }
}

impl Default for ThreadInfo {
    fn default() -> ThreadInfo {
        ThreadInfo::new()
    }
}

tokio::task_local! {
    /// The Python `threading.current_thread()` attributes of the request. The
    /// accessors skip silently outside the scope, like the Python code skips
    /// threads that have no such attribute (`hasattr(current_thread,
    /// 'query_count')` at sql_db.py:435).
    static THREAD_INFO: RefCell<ThreadInfo>;
}

/// Enter the thread-info scope of a request (the port's counterpart of the
/// attributes *existing* on the worker thread): the server wraps the request
/// handling with it, and `reset_thread_info()` runs inside.
pub async fn scope_thread_info<F: Future>(fut: F) -> F::Output {
    THREAD_INFO.scope(RefCell::new(ThreadInfo::new()), fut).await
}

/// `reset_thread_info()`: reset the counters of the current request. A no-op
/// outside the scope, like the Python version is on threads that never ran
/// the server request loop.
pub fn reset_thread_info() {
    THREAD_INFO.try_with(|info| *info.borrow_mut() = ThreadInfo::new()).ok();
}

/// `current_thread.query_count += 1` and `current_thread.query_time += delay`
/// (sql_db.py:435-439): the hook the cursor calls after every query. A no-op
/// outside the scope (`hasattr` check of the Python cursor).
pub fn add_query_time(delay: f64) {
    THREAD_INFO.try_with(|info| {
        let mut info = info.borrow_mut();
        info.query_count += 1;
        info.query_time += delay;
    }).ok();
}

/// `current_thread.cursor_mode = ...` (router.py:421/430/434).
pub fn set_cursor_mode(mode: impl Into<String>) {
    THREAD_INFO.try_with(|info| info.borrow_mut().cursor_mode = Some(mode.into())).ok();
}

/// `current_thread.rpc_model_method = ...` (service/model.py:104).
pub fn set_rpc_model_method(method: impl Into<String>) {
    THREAD_INFO.try_with(|info| info.borrow_mut().rpc_model_method = Some(method.into())).ok();
}

/// `current_thread.req_ident = ...` (router.py:542).
pub fn set_req_ident(ident_type: impl Into<String>, ident: impl Into<String>) {
    THREAD_INFO.try_with(|info| {
        info.borrow_mut().req_ident = Some((ident_type.into(), ident.into()));
    }).ok();
}

/// The counters of the current request, when the scope is entered (the
/// `current_thread.*` reads of `http_log`).
fn thread_info() -> Option<ThreadInfo> {
    THREAD_INFO.try_with(|info| info.borrow().clone()).ok()
}

/// `run_in_isolated_context(callback, *a, **kw)`: run `callback` with zeroed
/// counters, then add them back to the outer counters (`+=`: the counters of
/// the isolated run are *added* to the saved ones) and restore the markers.
/// A no-op save/restore outside the scope.
///
/// The Python version also runs the callback in a fresh
/// `contextvars.Context()`; the port runs it in the same task, so the
/// task-locals (the request itself) are shared — the isolation of the
/// counters is what the callers need.
pub async fn run_in_isolated_context<F, Fut, T>(callback: F) -> T
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = T>,
{
    let saved = thread_info();
    reset_thread_info();
    let result = callback().await;
    THREAD_INFO.try_with(|info| {
        let mut current = info.borrow_mut();
        if let Some(saved) = saved {
            current.query_count += saved.query_count; // +=
            current.query_time += saved.query_time; // +=
            current.perf_t0 = saved.perf_t0;
            current.cursor_mode = saved.cursor_mode;
            current.rpc_model_method = saved.rpc_model_method;
            current.req_ident = saved.req_ident;
        }
    }).ok();
    result
}

// ---------------------------------------------------------------------------
// http_log and its formatting
// ---------------------------------------------------------------------------

/// `_logger.isEnabledFor(level)`: consult the `log` crate's filter for the
/// given logger target (the Python levels map like `Logger::log` does).
fn is_enabled_for(target: &str, level: i32) -> bool {
    let log_level = match level {
        i32::MIN..=10 => log::Level::Debug,
        11..=20 => log::Level::Info,
        21..=30 => log::Level::Warn,
        _ => log::Level::Error,
    };
    log::logger().enabled(&log::Metadata::builder().level(log_level).target(target).build())
}

/// `http_log(level, msg, *args, req=None, res=None, extra={})`: log one HTTP
/// request line at the given level, when the logger is enabled for it.
///
/// :param level: a Python logging level number (odoo::loglevels).
/// :param msg: the message prefix (`'[REQ] '`, ...); the Python `*args`
///     %-format it — the port takes the message preformatted.
/// :param req: the request parts (the `h11.Request` of the Python call sites;
///     the port takes the `http` crate's request parts), `None` before the
///     request line is parsed.
/// :param res: the response parts (the `h11.Response`), `None` before the
///     response is sent.
/// :param extra: the `kwargs['extra']` overrides of the Python call sites
///     (`remote_addr` of the client, ...).
pub fn http_log(
    level: i32,
    msg: &str,
    req: Option<&http::request::Parts>,
    res: Option<&http::response::Parts>,
    extra: &Object,
) {
    if !is_enabled_for(_LOGGER_NAME, level) {
        return;
    }

    let mut http_extra = build_http_extra(req, res, extra);

    // Round the timings before they are formatted
    // (`extra['query_time'] = round(extra['query_time'], 3)`, same for
    // `remaining_time`).
    http_extra.query_time = python_round(http_extra.query_time, 3);
    http_extra.remaining_time = python_round(http_extra.remaining_time, 3);

    // Python: `if extra['http_headers'] and _logger_headers.isEnabledFor(DEBUG):
    //     extra['http_headers'] = pprint.pformat(list(extra['http_headers']))`
    // then `msg_format = _HTTP_FORMAT_HEADERS if ... else _HTTP_FORMAT` — the
    // same condition, so the headers line only appears pretty-printed.
    let with_headers = http_extra.http_headers.is_some()
        && is_enabled_for(_LOGGER_HEADERS_NAME, odoo::loglevels::DEBUG);
    let headers = if with_headers {
        Some(format_http_headers(http_extra.http_headers.as_deref().unwrap_or(&[])))
    } else {
        None
    };

    // Python:
    //   colored_extra = extra.copy()  # after the rounding and the pformat
    //   ... the config.colors substitutions ...
    //   uncolored_message = msg + (msg_format % extra)
    //   colored_message = msg + (msg_format % colored_extra)
    //   kwargs['extra']['colored_message'] = colored_message
    //   _logger.log(level, uncolored_message, ...)
    let colored = colorize_extra(&http_extra);
    let uncolored = format!("{msg}{}", format_line(&extra_fields(&http_extra), headers.as_deref()));
    let colored_message = format!("{msg}{}", format_line(&colored_fields(&http_extra, &colored), headers.as_deref()));
    // The port's `log` record has no `colored_message` extra (see the module
    // documentation): the colored variant is computed above (and unit-tested)
    // but dropped here.
    let _ = colored_message;

    odoo::netsvc::Logger::new(_LOGGER_NAME).log(level, uncolored);
}

/// The `extra` dict of `http_log`, built from the thread counters and the
/// request/response parts (the body of `http_log` before the rounding and the
/// colors).
fn build_http_extra(
    req: Option<&http::request::Parts>,
    res: Option<&http::response::Parts>,
    extra: &Object,
) -> HttpExtra {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or_default();
    let real_now = real_time();
    let thread = thread_info();

    // Python: `extra = dict(_HTTP_EXTRA, query_count=..., query_time=...,
    //     remaining_time=real_now - perf_t0 - query_time, date=format_date_time(now))`
    let mut http_extra = HttpExtra::defaults();
    if let Some(thread) = thread.as_ref() {
        http_extra.query_count = thread.query_count;
        http_extra.query_time = thread.query_time;
        http_extra.remaining_time = real_now - thread.perf_t0 - thread.query_time;
        http_extra.date = odoo_tools::send_file::http_date_from_timestamp(now);
    }
    // Python: `if th_cursor_mode := current_thread.cursor_mode:`
    if let Some(cursor_mode) = thread.as_ref().and_then(|thread| thread.cursor_mode.as_deref()) {
        http_extra.cursor_mode = cursor_mode.to_string();
    }
    // Python: `if th_req_ident := current_thread.req_ident:`
    if let Some((ident_type, ident)) = thread.as_ref().and_then(|thread| thread.req_ident.clone()) {
        let ident_type = match ident_type.as_str() {
            "session" => "S",
            "bearer" => "B",
            _ => "?",
        };
        http_extra.ident = format!("{ident_type}/{ident}");
    }

    if let Some(req) = req {
        // Python: `extra['http_headers'] = req.headers`
        http_extra.http_headers = Some(
            req.headers
                .iter()
                .map(|(name, value)| (name.as_str().to_string(), value.to_str().unwrap_or("").to_string()))
                .collect(),
        );
        // Python: the request line, with the `#rpc` suffix when the RPC layer
        // set `rpc_model_method`:
        //   b'%(method)s %(target)s#%(rpc)s HTTP/%(version)s'
        //   b'%(method)s %(target)s HTTP/%(version)s'
        // (`h11`'s `http_version` is the bare `1.1`; the `http` crate's
        // `Version` Debug already renders `HTTP/1.1`.)
        let method = req.method.as_str();
        let target = req
            .uri
            .path_and_query()
            .map(|path_and_query| path_and_query.as_str())
            .unwrap_or_else(|| req.uri.path());
        let version = format!("{:?}", req.version);
        http_extra.http_request_line = match thread.as_ref().and_then(|thread| thread.rpc_model_method.as_deref()) {
            Some(rpc) => format!("{method} {target}#{rpc} {version}"),
            None => format!("{method} {target} {version}"),
        };
    }

    if let Some(res) = res {
        // Python: `extra['http_response_status'] = res.status_code`
        http_extra.http_response_status = res.status.as_str().to_string();
        // Python: `extra['http_headers'] = res.headers`
        http_extra.http_headers = Some(
            res.headers
                .iter()
                .map(|(name, value)| (name.as_str().to_string(), value.to_str().unwrap_or("").to_string()))
                .collect(),
        );
        let headers_get = |name: &str| {
            http::header::HeaderName::try_from(name)
                .ok()
                .and_then(|name| res.headers.get(name))
                .and_then(|value| value.to_str().ok())
                .map(str::to_string)
        };
        // Python: `int(res_content_length) if res_content_length is not None
        //     else 0 if res.status_code in _NO_BODY_STATUS else 'stream'`
        let res_content_length = headers_get("content-length");
        http_extra.http_response_body = match res_content_length {
            Some(content_length) => content_length
                .trim()
                .parse::<i64>()
                .map(|length| length.to_string())
                .unwrap_or(content_length),
            None => {
                if _NO_BODY_STATUS.contains(&res.status.as_u16()) {
                    "0".to_string()
                } else {
                    "stream".to_string()
                }
            }
        };
        // Python: `"Thu, 30 Apr 2026 16:18:06 GMT" => "30/Apr/2026 16:18:06"`
        // (`res_http_date[5:-4].replace(' ', '/', 2)`); a response without a
        // Date header would crash the Python logger, the port keeps the
        // fallback date.
        if let Some(res_http_date) = headers_get("date") {
            let date = res_http_date.as_str();
            if date.len() >= 9 {
                http_extra.date = date[5..date.len() - 4].replacen(' ', "/", 2);
            }
        }
    }

    // Python: `extra.update(kwargs.get('extra', {}))`
    http_extra.apply_overrides(extra);
    http_extra
}

/// Python `round(value, ndigits)` (half-to-even); the port rounds the log
/// timings with it before formatting (`str(round(x, 3))` keeps Python's float
/// repr, e.g. `1.0`).
fn python_round(value: f64, ndigits: i32) -> f64 {
    let factor = 10f64.powi(ndigits);
    (value * factor).round() / factor
}

/// The colored substitutions of `http_log` (`colored_extra`): each field is
/// `Some(colored text)` when `config.colors[...]` is on and the color
/// functions apply.
#[derive(Clone, Debug, Default)]
struct ColoredExtra {
    query_count: Option<String>,
    query_time: Option<String>,
    remaining_time: Option<String>,
    http_request_line: Option<String>,
    cursor_mode: Option<String>,
    http_response_body: Option<String>,
    ident: Option<String>,
}

/// The color substitutions of `http_log` (server_log.py:165-181).
fn colorize_extra(extra: &HttpExtra) -> ColoredExtra {
    let config = odoo::config::config();
    let colors = &config.colors;
    let mut colored = ColoredExtra::default();

    if colors.perf {
        colored.query_count = Some(_colorize_query_count(extra.query_count));
        colored.query_time = Some(_colorize_query_time(extra.query_time));
        colored.remaining_time = Some(_colorize_remaining_time(extra.remaining_time));
    }

    if colors.http_request_line && extra.http_response_status != "-" {
        // Python: `_colorize_request_line(request_line, status)` — the status
        // is the `HTTPStatus(status)` of the response; an unparseable status
        // would raise ValueError in Python, the port falls back on 500 (the
        // log line must not crash the server).
        let status = extra
            .http_response_status
            .parse::<u16>()
            .unwrap_or(http::StatusCode::INTERNAL_SERVER_ERROR.as_u16());
        colored.http_request_line = Some(_colorize_request_line(&extra.http_request_line, status));
    }
    if colors.cursor_mode && extra.cursor_mode != "-" {
        colored.cursor_mode = Some(_colorize_cursor_mode(&extra.cursor_mode));
    }
    if colors.http_response_body {
        colored.http_response_body = Some(_colorize_body_length(&extra.http_response_body));
    }
    if colors.session_id {
        colored.ident = Some(_colorize_ident(&extra.ident));
    }

    colored
}

/// The plain values of the placeholders (`msg_format % extra`).
fn extra_fields(extra: &HttpExtra) -> Vec<(&'static str, String)> {
    vec![
        ("remote_addr", extra.remote_addr.clone()),
        ("ident", extra.ident.clone()),
        ("http_auth", extra.http_auth.clone()),
        ("date", extra.date.clone()),
        ("http_request_line", extra.http_request_line.clone()),
        ("http_response_status", extra.http_response_status.clone()),
        ("http_response_body", extra.http_response_body.clone()),
        ("query_count", extra.query_count.to_string()),
        ("query_time", py_float_repr(extra.query_time)),
        ("remaining_time", py_float_repr(extra.remaining_time)),
        ("cursor_mode", extra.cursor_mode.clone()),
    ]
}

/// The values of the placeholders for the colored line (`msg_format %
/// colored_extra`): the color substitutions replace the plain values.
fn colored_fields(extra: &HttpExtra, colored: &ColoredExtra) -> Vec<(&'static str, String)> {
    extra_fields(extra)
        .into_iter()
        .map(|(key, value)| {
            let value = match key {
                "query_count" => colored.query_count.clone().unwrap_or(value),
                "query_time" => colored.query_time.clone().unwrap_or(value),
                "remaining_time" => colored.remaining_time.clone().unwrap_or(value),
                "http_request_line" => colored.http_request_line.clone().unwrap_or(value),
                "cursor_mode" => colored.cursor_mode.clone().unwrap_or(value),
                "http_response_body" => colored.http_response_body.clone().unwrap_or(value),
                "ident" => colored.ident.clone().unwrap_or(value),
                _ => value,
            };
            (key, value)
        })
        .collect()
}

/// The `_HTTP_FORMAT(_HEADERS)?` substitution.
fn format_line(fields: &[(&'static str, String)], headers: Option<&str>) -> String {
    let lookup =
        |key: &str| fields.iter().find(|(name, _)| *name == key).map(|(_, value)| value.clone()).unwrap_or_default();
    let mut line = _HTTP_FORMAT
        .replace("{remote_addr}", &lookup("remote_addr"))
        .replace("{ident}", &lookup("ident"))
        .replace("{http_auth}", &lookup("http_auth"))
        .replace("{date}", &lookup("date"))
        .replace("{http_request_line}", &lookup("http_request_line"))
        .replace("{http_response_status}", &lookup("http_response_status"))
        .replace("{http_response_body}", &lookup("http_response_body"))
        .replace("{query_count}", &lookup("query_count"))
        .replace("{query_time}", &lookup("query_time"))
        .replace("{remaining_time}", &lookup("remaining_time"))
        .replace("{cursor_mode}", &lookup("cursor_mode"));
    if let Some(headers) = headers {
        line += &_HTTP_FORMAT_HEADERS_SUFFIX.replace("{http_headers}", headers);
    }
    line
}

/// `%(http_headers)s`: the `pprint.pformat(list(extra['http_headers']))` of
/// the Python `http_log` — one pair per line, the value hanging under the
/// name (pprint's layout for a list of 2-tuples).
fn format_http_headers(headers: &[(String, String)]) -> String {
    let items: Vec<String> = headers
        .iter()
        .map(|(name, value)| format!("('{}',\n  '{}')", name, value))
        .collect();
    format!("[{}\n]", items.join(",\n "))
}

/// Python's float repr (`str(round(x, 3))`): `1.0`, `0.123`.
fn py_float_repr(value: f64) -> String {
    odoo::value::py_float_repr(value)
}

// ---------------------------------------------------------------------------
// The color helpers (`_colorize_*`)
// ---------------------------------------------------------------------------

/// `COLOR_PATTERN % (fg, bg, text)` — the byte sequence of
/// `odoo::logging::COLOR_PATTERN` (`\x1b[1;%dm\x1b[1;%dm%s\x1b[0m`).
fn color_pattern(fg: i32, bg: i32, text: &str) -> String {
    format!("\x1b[1;{fg}m\x1b[1;{bg}m{text}\x1b[0m")
}

/// `TRUE_COLOR_PATTERN % (color, text)` — the byte sequence of
/// `odoo::logging::TRUE_COLOR_PATTERN` (`\x1b[38;5;%dm%s\x1b[0m`).
fn true_color_pattern(color: i32, text: &str) -> String {
    format!("\x1b[38;5;{color}m{text}\x1b[0m")
}

/// `_colorize_ident(ident)`: colorize the session id with the pid colors
/// (`PID_COLORS[int.from_bytes(ident.encode()) % len(PID_COLORS)]` — the
/// big-endian integer of the UTF-8 bytes modulo the palette length; the port
/// folds the modulo over the bytes, which is equivalent).
fn _colorize_ident(ident: &str) -> String {
    if ident == "-" {
        return "-".to_string();
    }
    let mut acc: u64 = 0;
    for byte in ident.as_bytes() {
        acc = (acc * 256 + u64::from(*byte)) % PID_COLORS.len() as u64;
    }
    let color = PID_COLORS[acc as usize];
    true_color_pattern(color, ident)
}

/// `_colorize_request_line(request_line, status)`: return ``request_line`` as
/// a colored string depending on ``status``.
fn _colorize_request_line(request_line: &str, status: u16) -> String {
    if status == 200 {
        return request_line.to_string();
    }
    let status = http::StatusCode::from_u16(status).unwrap_or(http::StatusCode::INTERNAL_SERVER_ERROR);
    if status == http::StatusCode::NOT_MODIFIED {
        return color_pattern(30 + CYAN, 40 + DEFAULT, request_line);
    }
    if status == http::StatusCode::NOT_FOUND {
        return color_pattern(30 + YELLOW, 40 + DEFAULT, request_line);
    }
    if status.is_informational() || status.is_success() {
        return format!("{BOLD_SEQ}{request_line}{RESET_SEQ}");
    }
    if status.is_redirection() {
        return color_pattern(30 + GREEN, 40 + DEFAULT, request_line);
    }
    if status.is_client_error() {
        return format!("{BOLD_SEQ}{}", color_pattern(30 + RED, 40 + DEFAULT, request_line));
    }
    // status.is_server_error, and bad status codes
    format!("{BOLD_SEQ}{}", color_pattern(30 + MAGENTA, 40 + DEFAULT, request_line))
}

/// `_colorize_range(value, format, low, high)`: return ``value`` as a colored
/// string, ``formatted`` being the value already rendered with the caller's
/// `format`:
///
/// * ``high < value``: red
/// * ``low < value < high``: yellow
/// * ``value < low``: no color
fn _colorize_range(value: f64, formatted: &str, low: f64, high: f64) -> String {
    if value > high {
        return color_pattern(30 + RED, 40 + DEFAULT, formatted);
    }
    if value > low {
        return color_pattern(30 + YELLOW, 40 + DEFAULT, formatted);
    }
    formatted.to_string()
}

/// `_colorize_query_count = functools.partial(_colorize_range, format='%d',
/// low=100, high=1000)`.
fn _colorize_query_count(value: u64) -> String {
    _colorize_range(value as f64, &value.to_string(), 100.0, 1000.0)
}

/// `_colorize_query_time = functools.partial(_colorize_range, format='%.3f',
/// low=.1, high=3)`.
fn _colorize_query_time(value: f64) -> String {
    _colorize_range(value, &format!("{value:.3}"), 0.1, 3.0)
}

/// `_colorize_remaining_time = functools.partial(_colorize_range,
/// format='%.3f', low=1, high=5)`.
fn _colorize_remaining_time(value: f64) -> String {
    _colorize_range(value, &format!("{value:.3}"), 1.0, 5.0)
}

/// `_colorize_body_length(body_length)`: return ``body_length`` as a colored
/// string.
///
/// It is colored in red when the length is higher than the maximum body
/// length we accept (128 MiB). It is colored in yellow when we don't
/// know the length (stream) or when the length is higher than the
/// largest form we accept (10 MiB). Otherwise the length is returned
/// with no color.
fn _colorize_body_length(body_length: &str) -> String {
    if body_length == "-" {
        return body_length.to_string();
    }
    if body_length == "stream" {
        return color_pattern(30 + YELLOW, 40 + DEFAULT, body_length);
    }
    // Python: `_colorize_range(int(body_length), '%s', ...)` — `%s` of the int
    let value = body_length.trim().parse::<i64>().unwrap_or(0);
    _colorize_range(
        value as f64,
        &value.to_string(),
        MAX_FORM_SIZE as f64,
        DEFAULT_MAX_CONTENT_LENGTH as f64,
    )
}

/// `_colorize_cursor_mode(cursor_mode)`: return ``cursor_mode`` as a colored
/// string.
///
/// * Requests read-only: green.
/// * Requests read/write: yellow.
/// * Requests that were attempted with a read-only cursor, but failed
///   and had to be repeated using a read/write one: red.
fn _colorize_cursor_mode(cursor_mode: &str) -> String {
    let cursor_mode_color = if cursor_mode == "ro->rw" {
        RED
    } else if cursor_mode == "rw" {
        YELLOW
    } else {
        GREEN // the Python ternary falls through on any other value
    };
    color_pattern(30 + cursor_mode_color, 40 + DEFAULT, cursor_mode)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// The default placeholders format the fallback line of `_HTTP_EXTRA`.
    #[test]
    fn test_format_http_line_defaults() {
        let extra = HttpExtra::defaults();
        let colored = colorize_extra(&extra);
        let line = format_line(&extra_fields(&extra), None);
        assert_eq!(
            line,
            "- - - [30/Feb/1970 00:00:00] \"- - HTTP/?\" - - 0 0.0 0.0 -"
        );
        // the colored variant matches while no color applies to defaults
        assert_eq!(format_line(&colored_fields(&extra, &colored), None), line);
    }

    /// The timings are formatted like Python's `str(round(x, 3))` floats.
    #[test]
    fn test_format_http_line_timings() {
        let mut extra = HttpExtra::defaults();
        extra.query_count = 42;
        extra.query_time = python_round(1.23456, 3);
        extra.remaining_time = python_round(2.0, 3);
        let line = format_line(&extra_fields(&extra), None);
        assert!(line.ends_with("42 1.235 2.0 -"), "{line}");
    }

    /// A full line from request and response parts (the `server.py:_log`
    /// shapes).
    #[test]
    fn test_build_http_extra_req_and_res() {
        let (req, _) = http::Request::builder()
            .method("GET")
            .uri("/web/login?redirect=%2Fweb")
            .header("accept", "*/*")
            .body(())
            .unwrap()
            .into_parts();
        let (res, _) = http::Response::builder()
            .status(200)
            .header("content-length", "1234")
            .header("date", "Thu, 30 Apr 2026 16:18:06 GMT")
            .body(())
            .unwrap()
            .into_parts();

        let mut overrides = Object::new();
        overrides.insert("remote_addr".into(), Value::from("127.0.0.1"));
        let extra = build_http_extra(Some(&req), Some(&res), &overrides);

        assert_eq!(extra.remote_addr, "127.0.0.1");
        assert_eq!(extra.http_request_line, "GET /web/login?redirect=%2Fweb HTTP/1.1");
        assert_eq!(extra.http_response_status, "200");
        assert_eq!(extra.http_response_body, "1234");
        // `"Thu, 30 Apr 2026 16:18:06 GMT" => "30/Apr/2026 16:18:06"`
        assert_eq!(extra.date, "30/Apr/2026 16:18:06");
        // Python assigns `extra['http_headers'] = req.headers` then `= res.headers`
        // with a response: the response headers win
        let headers = extra.http_headers.clone().unwrap();
        assert!(headers.contains(&("content-length".to_string(), "1234".to_string())));

        let line = format_line(&extra_fields(&extra), None);
        assert_eq!(
            line,
            "127.0.0.1 - - [30/Apr/2026 16:18:06] \"GET /web/login?redirect=%2Fweb HTTP/1.1\" \
             200 1234 0 0.0 0.0 -"
        );
    }

    /// The `%(http_headers)s` line (`pprint.pformat` of the header pairs).
    #[test]
    fn test_format_http_headers() {
        let pretty = format_http_headers(&[
            ("host".to_string(), "localhost".to_string()),
            ("accept".to_string(), "*/*".to_string()),
        ]);
        assert_eq!(pretty, "[('host',\n  'localhost'),\n ('accept',\n  '*/*')\n]");
    }

    /// A response without Content-Length: `0` for the no-body statuses,
    /// `stream` otherwise.
    #[test]
    fn test_build_http_extra_no_body_statuses() {
        let (res, _) = http::Response::builder().status(204).body(()).unwrap().into_parts();
        let extra = build_http_extra(None, Some(&res), &Object::new());
        assert_eq!(extra.http_response_body, "0");
        assert_eq!(extra.http_response_status, "204");

        let (res, _) = http::Response::builder().status(200).body(()).unwrap().into_parts();
        let extra = build_http_extra(None, Some(&res), &Object::new());
        assert_eq!(extra.http_response_body, "stream");
    }

    /// The request line carries the `#rpc` suffix of `rpc_model_method`.
    #[tokio::test]
    async fn test_build_http_extra_rpc_suffix() {
        scope_thread_info(async {
            set_rpc_model_method("res.partner.read");
            let (req, _) = http::Request::builder()
                .method("POST")
                .uri("/web/dataset/call_kw")
                .body(())
                .unwrap()
                .into_parts();
            let extra = build_http_extra(Some(&req), None, &Object::new());
            assert_eq!(extra.http_request_line, "POST /web/dataset/call_kw#res.partner.read HTTP/1.1");

            reset_thread_info();
            let extra = build_http_extra(Some(&req), None, &Object::new());
            assert_eq!(extra.http_request_line, "POST /web/dataset/call_kw HTTP/1.1");
        })
        .await;
    }

    /// The `req_ident` marker renders as `S/...` / `B/...` / `?/...`.
    #[tokio::test]
    async fn test_build_http_extra_ident() {
        scope_thread_info(async {
            set_req_ident("session", "abcdefghij");
            let extra = build_http_extra(None, None, &Object::new());
            assert_eq!(extra.ident, "S/abcdefghij");

            reset_thread_info();
            set_req_ident("bearer", "token");
            let extra = build_http_extra(None, None, &Object::new());
            assert_eq!(extra.ident, "B/token");

            reset_thread_info();
            set_req_ident("device", "fingerprint");
            let extra = build_http_extra(None, None, &Object::new());
            assert_eq!(extra.ident, "?/fingerprint");
        })
        .await;
    }

    /// `_colorize_ident`: `-` passes through, the rest gets a stable true
    /// color (`int.from_bytes(ident.encode()) % len(PID_COLORS)`).
    #[test]
    fn test_colorize_ident() {
        assert_eq!(_colorize_ident("-"), "-");
        let colored = _colorize_ident("S/abcdefgh");
        let expected_color = {
            // the modulo folded over the bytes equals Python's big-endian
            // integer modulo
            let mut acc: u64 = 0;
            for byte in "S/abcdefgh".as_bytes() {
                acc = (acc * 256 + u64::from(*byte)) % PID_COLORS.len() as u64;
            }
            PID_COLORS[acc as usize]
        };
        assert_eq!(colored, format!("\x1b[38;5;{expected_color}mS/abcdefgh\x1b[0m"));
    }

    /// `_colorize_request_line`: the status classes of the Python function.
    #[test]
    fn test_colorize_request_line() {
        // 200 is not colored
        assert_eq!(_colorize_request_line("GET / HTTP/1.1", 200), "GET / HTTP/1.1");
        // NOT_MODIFIED: cyan
        assert_eq!(
            _colorize_request_line("GET / HTTP/1.1", 304),
            color_pattern(30 + CYAN, 40 + DEFAULT, "GET / HTTP/1.1")
        );
        // NOT_FOUND: yellow
        assert_eq!(
            _colorize_request_line("GET / HTTP/1.1", 404),
            color_pattern(30 + YELLOW, 40 + DEFAULT, "GET / HTTP/1.1")
        );
        // informational and success: bold
        let bold = |text: &str| format!("{BOLD_SEQ}{text}{RESET_SEQ}");
        assert_eq!(_colorize_request_line("GET / HTTP/1.1", 101), bold("GET / HTTP/1.1"));
        assert_eq!(_colorize_request_line("GET / HTTP/1.1", 204), bold("GET / HTTP/1.1"));
        // redirection: green
        assert_eq!(
            _colorize_request_line("GET / HTTP/1.1", 302),
            color_pattern(30 + GREEN, 40 + DEFAULT, "GET / HTTP/1.1")
        );
        // client error: bold + red
        assert_eq!(
            _colorize_request_line("GET / HTTP/1.1", 400),
            format!("{BOLD_SEQ}{}", color_pattern(30 + RED, 40 + DEFAULT, "GET / HTTP/1.1"))
        );
        // server error: bold + magenta
        assert_eq!(
            _colorize_request_line("GET / HTTP/1.1", 500),
            format!("{BOLD_SEQ}{}", color_pattern(30 + MAGENTA, 40 + DEFAULT, "GET / HTTP/1.1"))
        );
    }

    /// `_colorize_range`: the red/yellow/none thresholds.
    #[test]
    fn test_colorize_range() {
        assert_eq!(_colorize_range(50.0, "50", 100.0, 1000.0), "50");
        assert_eq!(
            _colorize_range(150.0, "150", 100.0, 1000.0),
            color_pattern(30 + YELLOW, 40 + DEFAULT, "150")
        );
        assert_eq!(
            _colorize_range(1500.0, "1500", 100.0, 1000.0),
            color_pattern(30 + RED, 40 + DEFAULT, "1500")
        );
        // the low bound itself is not colored (`value > low/high`); the high
        // bound is yellow (`value > low`)
        assert_eq!(_colorize_range(100.0, "100", 100.0, 1000.0), "100");
        assert_eq!(
            _colorize_range(1000.0, "1000", 100.0, 1000.0),
            color_pattern(30 + YELLOW, 40 + DEFAULT, "1000")
        );
    }

    /// `_colorize_query_count` / `_colorize_query_time` / `_colorize_remaining_time`.
    #[test]
    fn test_colorize_perf_values() {
        assert_eq!(_colorize_query_count(0), "0");
        assert_eq!(_colorize_query_count(150), color_pattern(30 + YELLOW, 40 + DEFAULT, "150"));
        assert_eq!(_colorize_query_count(2000), color_pattern(30 + RED, 40 + DEFAULT, "2000"));

        assert_eq!(_colorize_query_time(0.05), "0.050");
        assert_eq!(_colorize_query_time(0.5), color_pattern(30 + YELLOW, 40 + DEFAULT, "0.500"));
        assert_eq!(_colorize_query_time(4.0), color_pattern(30 + RED, 40 + DEFAULT, "4.000"));

        assert_eq!(_colorize_remaining_time(0.5), "0.500");
        assert_eq!(_colorize_remaining_time(2.0), color_pattern(30 + YELLOW, 40 + DEFAULT, "2.000"));
        assert_eq!(_colorize_remaining_time(6.0), color_pattern(30 + RED, 40 + DEFAULT, "6.000"));
    }

    /// `_colorize_body_length`: `-`, `stream` and the size thresholds.
    #[test]
    fn test_colorize_body_length() {
        assert_eq!(_colorize_body_length("-"), "-");
        assert_eq!(
            _colorize_body_length("stream"),
            color_pattern(30 + YELLOW, 40 + DEFAULT, "stream")
        );
        assert_eq!(_colorize_body_length("1234"), "1234");
        assert_eq!(
            _colorize_body_length("20000000"), // > MAX_FORM_SIZE (10MiB)
            color_pattern(30 + YELLOW, 40 + DEFAULT, "20000000")
        );
        assert_eq!(
            _colorize_body_length("200000000"), // > DEFAULT_MAX_CONTENT_LENGTH (128MiB)
            color_pattern(30 + RED, 40 + DEFAULT, "200000000")
        );
    }

    /// `_colorize_cursor_mode`: ro green, rw yellow, ro->rw red.
    #[test]
    fn test_colorize_cursor_mode() {
        assert_eq!(_colorize_cursor_mode("ro"), color_pattern(30 + GREEN, 40 + DEFAULT, "ro"));
        assert_eq!(_colorize_cursor_mode("rw"), color_pattern(30 + YELLOW, 40 + DEFAULT, "rw"));
        assert_eq!(_colorize_cursor_mode("ro->rw"), color_pattern(30 + RED, 40 + DEFAULT, "ro->rw"));
    }

    /// The task-local counters: reset, add, set, and the no-op outside the
    /// scope (`hasattr` semantics of the Python thread attributes).
    #[tokio::test]
    async fn test_thread_info_task_local() {
        reset_thread_info();
        add_query_time(0.5);
        assert!(thread_info().is_none());

        scope_thread_info(async {
            let info = thread_info().unwrap();
            assert_eq!(info.query_count, 0);
            assert_eq!(info.cursor_mode, None);

            add_query_time(0.25);
            add_query_time(0.25);
            set_cursor_mode("rw");
            set_rpc_model_method("res.partner.read");
            set_req_ident("session", "abcdefghij");

            let info = thread_info().unwrap();
            assert_eq!(info.query_count, 2);
            assert!((info.query_time - 0.5).abs() < 1e-9);
            assert_eq!(info.cursor_mode.as_deref(), Some("rw"));
            assert_eq!(info.rpc_model_method.as_deref(), Some("res.partner.read"));
            assert_eq!(
                info.req_ident.as_ref().map(|(kind, ident)| (kind.as_str(), ident.as_str())),
                Some(("session", "abcdefghij"))
            );

            // `reset_thread_info()` zeroes everything
            reset_thread_info();
            let info = thread_info().unwrap();
            assert_eq!(info.query_count, 0);
            assert_eq!(info.cursor_mode, None);
        })
        .await;
    }

    /// `run_in_isolated_context`: the isolated counters are ADDED back to the
    /// outer ones, the markers are restored.
    #[tokio::test]
    async fn test_run_in_isolated_context() {
        scope_thread_info(async {
            add_query_time(1.0);
            set_cursor_mode("ro");
            set_req_ident("session", "outer-sid");

            let result = run_in_isolated_context(|| async {
                // fresh counters inside
                let info = thread_info().unwrap();
                assert_eq!(info.query_count, 0);
                assert_eq!(info.cursor_mode, None);
                add_query_time(2.5);
                add_query_time(0.5);
                set_cursor_mode("rw"); // the marker of the isolated run
                42
            })
            .await;
            assert_eq!(result, 42);

            let info = thread_info().unwrap();
            // query_count += query_count (0 + 3), query_time += query_time
            assert_eq!(info.query_count, 3);
            assert!((info.query_time - 4.0).abs() < 1e-9);
            // the markers come back from the outer scope
            assert_eq!(info.cursor_mode.as_deref(), Some("ro"));
            assert_eq!(
                info.req_ident.as_ref().map(|(kind, ident)| (kind.as_str(), ident.as_str())),
                Some(("session", "outer-sid"))
            );
        })
        .await;
    }
}
