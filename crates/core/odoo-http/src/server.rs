//! Port of `odoo/http/server.py` (unit: http-server).
//!
//! The Python file is the raw-socket HTTP layer every server mode shares: an
//! h11 connection over the accepted socket (`HTTPSocket`), the WSGI environ
//! builder (`_make_environ`), the `process_request` / `start_response` dance
//! and the `HTTPBodyReader` the WSGI application reads its body through. The
//! port sits on hyper instead of h11 (docs/HTTP_DESIGN.md §9): hyper parses
//! HTTP/1.1 on the connection and drives one request at a time through
//! [`HTTPService`], which carries the per-request steps of
//! `HTTPSocket.process_request` — the thread-info scope of server_log, the
//! target/header checks, the application call, the mandatory headers of
//! `start_response` and the request/response logging of `_log`.
//!
//! The mapping:
//!
//! - `HTTPSocket.__init__` / `process_request`: [`HTTPSocket`] keeps the
//!   accepted socket, the client address and the `prelude` bytes; the
//!   connection is served by hyper (`serve_connection` with `with_upgrades()`,
//!   with [`SocketIo`] as the stand-in of hyper-util's `TokioIo`), whose
//!   per-request callbacks are [`HTTPService`]. The
//!   `h11.SWITCHED_PROTOCOL` branch of the Python method (the websocket
//!   handshake answering 101, server.py:263-278) is hyper's upgrade
//!   mechanism — [`crate::ws`] carries the application side of it.
//! - `start_response(status, response_headers)`: [`start_response`] — the
//!   status and the header list are the fields of the application's response
//!   already; the mandatory `Connection` / `Server` / `Date` headers are
//!   added like the Python does (one request per connection, the Python
//!   `connection: close` default).
//! - `_log`: [`_log`] — `server_log::http_log` with the `http` crate's
//!   request/response parts standing for the h11 objects.
//! - `_verify_target` / `_verify_headers`: the same checks, on the parsed
//!   request ([`RemoteProtocolError`] stands for `h11.RemoteProtocolError`
//!   with its `error_status_hint`).
//! - `_make_environ`: dropped with WSGI — the environ consumers of the port
//!   read the `http` crate types (the header filtering, the CONTENT_TYPE /
//!   CONTENT_LENGTH extraction and the `wsgi.*` flags have no consumer; the
//!   ProxyFix rewrite of `REMOTE_ADDR` is in `Application::serve`). What
//!   remains is [`request_ip`] (the `ip` attribute, client address until the
//!   X-Forwarded-For header) and the peer address handed to the application
//!   through the `ConnectInfo` request extension (the `REMOTE_ADDR` of the
//!   environ — read back by `Application::serve` at integration).
//! - `HTTPBodyReader`: dropped — the request body is hyper's
//!   `hyper::body::Incoming`, read under the size limits of
//!   `Application::serve` (the 413 page) and of http-core's form parsing;
//!   the `TimeoutError` → 408 and `RemoteProtocolError` → 4xx mappings are
//!   hyper's.
//!
//! The service servers of odoo-service accept the connections and call
//! [`HTTPSocket::process_request`]; [`serve`] is the axum serving loop of the
//! threaded mode over a listener they bind and hand over.

use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::{Context, Poll};

use axum::body::Body;
use axum::extract::ConnectInfo;
use bytes::Bytes;
use http::header::{CONNECTION, CONTENT_LENGTH, DATE, SERVER, UPGRADE};
use http::{HeaderMap, HeaderValue};
use hyper::body::Incoming;
use hyper::rt::ReadBufCursor;
use hyper::server::conn::http1;
use once_cell::sync::Lazy;
use tokio::io::ReadBuf as TokioReadBuf;
use tokio::net::{TcpListener, TcpStream};

use odoo::prelude::*;
use odoo::{config, loglevels};
use odoo_tools::send_file::http_date_from_timestamp;
use tower::Service as _;

use crate::router::{self, ApplicationService};
use crate::server_log::{http_log, reset_thread_info, scope_thread_info};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Buffer size for recv() calls.
///
/// 16kiB to match nginx's default client_body_buffer_size. The port reads
/// through hyper, which sizes its own buffers; the constant keeps the Python
/// correspondence (and the reads of the service units, when they pre-read the
/// prelude themselves).
pub const RECV_SIZE: usize = 16384;

/// The h11 buffer size limit of the Python connection
/// (`max_incomplete_event_size`): an incomplete request line + headers block
/// bigger than this is a protocol error. The port maps it onto hyper's
/// `max_header_size` of the connection builder.
pub const MAX_INCOMPLETE_EVENT_SIZE: usize = 16384;

/// No need to conceal the server agent as Odoo MUST run behind a web server
/// (apache/nginx/...), which is gonna replace it with its own.
///
/// `SERVER_SOFTWARE`: the Python joins `odoo/{release.series}`,
/// `h11.PRODUCT_ID` and wsgiref's `sys_version` (Python/x.y.z); the port
/// names the Rust HTTP stack instead of h11 and the Python interpreter.
pub static SERVER_SOFTWARE: Lazy<String> =
    Lazy::new(|| format!("odoo/{} hyper/1", odoo::release::SERIES));

/// `SERVER_AGENT`: the bytes of `SERVER_SOFTWARE.encode()`, the value of the
/// `Server` header.
pub static SERVER_AGENT: Lazy<HeaderValue> = Lazy::new(|| {
    HeaderValue::from_bytes(SERVER_SOFTWARE.as_bytes())
        .expect("SERVER_SOFTWARE is a valid header value")
});

/// `time.time()`.
fn time_time() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64())
        .unwrap_or_default()
}

/// `format_date_time(time.time())` (wsgiref.handlers): the RFC 7231 date of
/// the `Date` headers.
fn http_date_now() -> String {
    http_date_from_timestamp(time_time())
}

// ---------------------------------------------------------------------------
// The request checks (_verify_target / _verify_headers)
// ---------------------------------------------------------------------------

/// The `h11.RemoteProtocolError` of the Python code: a protocol error with
/// the status the response should use (`error_status_hint`).
struct RemoteProtocolError {
    message: &'static str,
    error_status_hint: u16,
}

/// `_verify_target(target)`: the request target must be origin-form.
///
/// RFC9112 says in #3.2:
/// 1. Clients MUST use origin-form when talking to origin servers.
/// 2. Proxies MUST convert absolute-form to origin-from + Host.
/// 3. Servers MUST convert absolute-form to origin-from + Host
/// We ignore this third point as Odoo MUST be deployed behind a
/// proxy and both the clients and proxies MUST NOT send
/// absolute-form request targets. If we receive an absolute-form
/// it likely is a rogue client.
///
/// The Python takes the raw target bytes; the port takes the target string
/// hyper parsed (`Uri::as_str`).
fn _verify_target(target: &str) -> Result<(), RemoteProtocolError> {
    if !target.starts_with('/') && target != "*" {
        return Err(RemoteProtocolError {
            message: "target is not origin-form",
            error_status_hint: 400,
        });
    }
    Ok(())
}

/// `_verify_headers(headers)`: reject the requests carrying both
/// Content-Length and Transfer-Encoding.
///
/// RFC9112 says in #field.transfer-encoding:
/// Transfert-Encoding and Content-Length can be both present in the
/// headers, in which case Transfert-Encoding takes precedent over
/// Content-Length, but it can make it vulnerable to request smuggling
/// or splitting. "A server MAY reject a request that contains both
/// Content-Length and Transfer-Encoding".
fn _verify_headers(headers: &HeaderMap) -> Result<(), RemoteProtocolError> {
    let has_transfer_encoding = headers.contains_key("transfer-encoding");
    let has_content_length = headers.contains_key("content-length");
    if has_transfer_encoding && has_content_length {
        return Err(RemoteProtocolError {
            message: "can't use both Content-Length and Transfer-Encoding",
            error_status_hint: 400,
        });
    }
    Ok(())
}

/// The request checks of `process_request` (`_verify_target` and
/// `_verify_headers` on the parsed request).
fn check_protocol(parts: &http::request::Parts) -> Result<(), RemoteProtocolError> {
    _verify_target(&parts.uri.to_string())?;
    _verify_headers(&parts.headers)
}

/// The `h11.Response` of the protocol-error path (`error_status_hint`, with
/// the date, server, `connection: close` and `content-length: 0` headers —
/// "Fail with a 4xx and close the socket. Do not bother with a reason or a
/// body."). hyper writes it and closes the connection with it.
fn protocol_error_response(error: &RemoteProtocolError) -> http::Response<Body> {
    log::debug!("HTTP protocol error: {}", error.message);
    http::Response::builder()
        .status(error.error_status_hint)
        .header(DATE, http_date_now())
        .header(SERVER, SERVER_AGENT.clone())
        .header(CONNECTION, "close")
        .header(CONTENT_LENGTH, "0")
        .body(Body::empty())
        .expect("the protocol error response builds")
}

// ---------------------------------------------------------------------------
// HTTPSocket
// ---------------------------------------------------------------------------

/// One accepted client connection (`HTTPSocket`): the Python object carries
/// the socket, the client address and the h11 connection; the port keeps the
/// socket pieces and serves the connection through hyper — the h11
/// connection, `h11request` and `h11response` are hyper's.
pub struct HTTPSocket {
    /// `sock`: the client connection.
    sock: TcpStream,
    /// `addr`: the client address.
    addr: SocketAddr,
    /// The `prelude` argument (bytes already received, always empty at the
    /// call sites of the Python): handed to hyper before the socket reads.
    prelude: Bytes,
}

impl HTTPSocket {
    /// `HTTPSocket(client_sock, client_addr)`.
    pub fn new(client_sock: TcpStream, client_addr: SocketAddr) -> HTTPSocket {
        HTTPSocket::new_with_prelude(client_sock, client_addr, Bytes::new())
    }

    /// `HTTPSocket(client_sock, client_addr, prelude=...)`.
    pub fn new_with_prelude(
        client_sock: TcpStream,
        client_addr: SocketAddr,
        prelude: Bytes,
    ) -> HTTPSocket {
        HTTPSocket { sock: client_sock, addr: client_addr, prelude }
    }

    /// `process_request()`: receive the HTTP request, run the application,
    /// send the response.
    ///
    /// The Python method handles exactly one request (the responses carry
    /// `connection: close`, `start_response` adds it) and the callers close
    /// the socket afterwards; the port serves the connection with hyper,
    /// which stops after the first response for the same reason, and the
    /// socket is closed when the stream drops (the `finally` of the callers).
    pub async fn process_request(self) {
        let HTTPSocket { sock, addr, prelude } = self;
        let service = HTTPService::new(Some(addr));
        let io = SocketIo { io: sock, prelude };
        let mut builder = http1::Builder::new();
        // The `max_incomplete_event_size` of the h11 connection.
        builder.max_header_size(MAX_INCOMPLETE_EVENT_SIZE as usize);
        // `with_upgrades()`: keep serving after a 101 response and hand the
        // raw connection over (`hyper::upgrade::on`), the hyper stand-in of
        // the `h11.SWITCHED_PROTOCOL` branch of the Python method
        // (server.py:263-278 — the websocket handshake; see `crate::ws`).
        if let Err(error) = builder.serve_connection(io, service).with_upgrades().await {
            if error.is_parse() || error.is_user() || error.is_timeout() {
                // `except h11.RemoteProtocolError` — hyper answered with a
                // 4xx and closed the socket; log the line the Python error
                // path logs (`self._log(logging.INFO, '')`, no request, no
                // application response).
                log::debug!("HTTP protocol error: {error}");
                let mut extra = Object::new();
                extra.insert("remote_addr".into(), Value::from(addr.ip().to_string()));
                http_log(loglevels::INFO, "", None, None, &extra);
            } else {
                // `except ConnectionError: return` — the client hung up
                // while receiving or sending, there is nothing to answer.
                log::debug!("connection error: {error}");
            }
        }
    }
}

/// The `TokioIo` adapter of hyper-util (hyper-util is not a dependency of
/// this crate): a tokio stream over hyper's `rt::Read` / `rt::Write`. The
/// `prelude` bytes of `HTTPSocket.__init__` are handed over before the
/// socket reads. The `ws` tests reuse it to serve a hyper connection over a
/// raw socket without the whole application.
pub(crate) struct SocketIo<T> {
    io: T,
    prelude: Bytes,
}

impl<T> SocketIo<T> {
    /// A connection with no prelude (the test serving path).
    #[cfg(test)]
    pub(crate) fn plain(io: T) -> SocketIo<T> {
        SocketIo { io, prelude: Bytes::new() }
    }
}

impl<T: tokio::io::AsyncRead + Unpin> hyper::rt::Read for SocketIo<T> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        mut buf: ReadBufCursor<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        // The prelude comes first, whatever the connection buffer is.
        if !this.prelude.is_empty() {
            let n = this.prelude.len().min(buf.remaining());
            let chunk = this.prelude.split_to(n);
            buf.put_slice(&chunk);
            return Poll::Ready(Ok(()));
        }
        let slice = unsafe {
            // SAFETY: the bytes are initialized by the tokio read below (its
            // `ReadBuf::uninit` tracks the initialization) and exactly n of
            // them are marked as filled on the cursor before returning.
            buf.as_mut()
        };
        let mut read_buf = TokioReadBuf::uninit(slice);
        match Pin::new(&mut this.io).poll_read(cx, &mut read_buf) {
            Poll::Ready(Ok(())) => {
                let n = read_buf.filled().len();
                unsafe {
                    // SAFETY: the n bytes the read filled are initialized.
                    buf.advance(n);
                }
                Poll::Ready(Ok(()))
            }
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl<T: tokio::io::AsyncWrite + Unpin> hyper::rt::Write for SocketIo<T> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().io).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().io).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().io).poll_shutdown(cx)
    }

    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().io).poll_write_vectored(cx, bufs)
    }
}

// ---------------------------------------------------------------------------
// HTTPService — the per-request processing
// ---------------------------------------------------------------------------

/// The per-request processing of a connection, shared by the two serving
/// paths (`HTTPSocket::process_request` here, and the axum fallback of
/// [`serve`]): it is the body of the Python `HTTPSocket.process_request` —
/// the thread-info scope, the request checks, the application call, the
/// mandatory headers of `start_response` and the logging. It delegates the
/// serving to the application of `router.root` (`ApplicationService`).
#[derive(Clone, Debug, Default)]
pub struct HTTPService {
    /// The accepted client address (`HTTPSocket.addr`); `None` when the
    /// address comes from the request extensions (the `ConnectInfo` the
    /// `into_make_service_with_connect_info` of [`serve`] adds).
    peer_addr: Option<SocketAddr>,
}

impl HTTPService {
    /// `HTTPService(client_addr)`: `None` reads the client address from the
    /// request extensions.
    pub fn new(peer_addr: Option<SocketAddr>) -> HTTPService {
        HTTPService { peer_addr }
    }

    /// The per-request processing: `reset_thread_info()`, the request
    /// checks, the `[REQ]` log, the application call
    /// (`root(wsgi_environ, self.start_response)`), `start_response` and its
    /// `[RES]` log; the final log happens when the body is done (the
    /// counting stream of [`start_response`]).
    async fn process_request(&self, request: http::Request<Body>) -> axum::response::Response {
        // The client address: the accepted socket or the ConnectInfo
        // extension of the axum::serve path.
        let peer = self
            .peer_addr
            .or_else(|| request.extensions().get::<ConnectInfo<SocketAddr>>().map(|info| info.0));

        let (mut parts, body) = request.into_parts();
        // `environ['REMOTE_ADDR'] = self.addr[0]`: hand the peer address to
        // the application (read back by Application::serve at integration —
        // see the status file).
        if let Some(peer) = peer {
            parts.extensions.insert(ConnectInfo(peer));
        }
        let req_parts = parts.clone();
        // `self.ip` — the client address until we find the X-Forwarded-For
        // header (the ProxyFix step of `_make_environ`; `Application::serve`
        // applies the same rewrite to the request's remote address).
        let ip = request_ip(peer, &parts.headers, config::config().proxy_mode);

        scope_thread_info(async move {
            // `reset_thread_info()`: the first statement of process_request.
            reset_thread_info();

            // Receive the HTTP request (hyper parsed it) and verify it.
            if let Err(error) = check_protocol(&parts) {
                // There is an error in the HTTP request. Fail with a 4xx and
                // close the socket. Do not bother with a reason or a body.
                let response = protocol_error_response(&error);
                let (res_parts, body) = response.into_parts();
                _log(
                    loglevels::INFO,
                    "",
                    ip.as_deref(),
                    None,
                    Some(&res_parts),
                    &Object::new(),
                );
                return http::Response::from_parts(res_parts, body);
            }

            // We got our request: log the request line and the headers.
            _log(loglevels::DEBUG, "[REQ] ", ip.as_deref(), Some(&req_parts), None, &Object::new());

            // Pass the request into the application: it'll call
            // start_response() with the http response line and headers, then
            // return the response whose body we are yet to send
            // (`root(wsgi_environ, self.start_response)`).
            let mut application = ApplicationService(router::root());
            let response = match application.call(http::Request::from_parts(parts, body)).await {
                Ok(response) => response,
                Err(error) => match error {}, // Infallible
            };

            // `start_response(status, response_headers)`: the mandatory
            // headers, the `[RES]` log, and the body wrapped in the counting
            // stream for the final log.
            start_response(response, ip.as_deref(), &req_parts)
        })
        .await
    }
}

impl tower::Service<http::Request<Body>> for HTTPService {
    type Response = axum::response::Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: http::Request<Body>) -> Self::Future {
        let this = self.clone();
        Box::pin(async move { Ok(this.process_request(request).await) })
    }
}

/// The hyper service of the connection path (`serve_connection`): the body
/// of the request is hyper's `Incoming`, wrapped into the axum body.
impl hyper::service::Service<http::Request<Incoming>> for HTTPService {
    type Response = axum::response::Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn call(&self, request: http::Request<Incoming>) -> Self::Future {
        let this = self.clone();
        Box::pin(async move { Ok(this.process_request(request.map(Body::new)).await) })
    }
}

/// The `ip` attribute of the Python socket: the client address (`addr[0]`)
/// until we find the X-Forwarded-For header — the ProxyFix step of
/// `_make_environ` (`config['proxy_mode'] and environ.get('HTTP_X_FORWARDED_HOST')`),
/// the same rewrite `Application::serve` applies to the request's remote
/// address. `None` keeps the `-` fallback of the log line (the Python always
/// has a peer address).
fn request_ip(peer: Option<SocketAddr>, headers: &HeaderMap, proxy_mode: bool) -> Option<String> {
    let mut ip = peer.map(|addr| addr.ip().to_string());
    if proxy_mode && headers.contains_key("x-forwarded-host") {
        if let Some(forwarded) = forwarded_last(headers, "x-forwarded-for") {
            ip = Some(forwarded);
        }
    }
    ip
}

/// The last non-empty value of a (possibly repeated) `X-Forwarded-*` header
/// (the `ProxyFix(x_for=1)` semantics; the helper of router.rs is private
/// there, this file carries the same rewrite).
fn forwarded_last(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(name)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(',').map(str::trim).map(str::to_string).collect::<Vec<_>>())
        .filter(|value| !value.is_empty())
        .next_back()
}

/// `_log(level, msg, req=None, res=None, **kwargs)`: `http_log` with the
/// client address as the default `remote_addr` extra
/// (`kwargs.setdefault('extra', {}).setdefault('remote_addr', self.ip)`).
/// The Python method reads `self.h11request` / `self.h11response` for the
/// defaults; the port takes them explicitly.
fn _log(
    level: i32,
    msg: &str,
    ip: Option<&str>,
    req: Option<&http::request::Parts>,
    res: Option<&http::response::Parts>,
    extra: &Object,
) {
    let mut extra = extra.clone();
    if let Some(ip) = ip {
        extra.entry("remote_addr".to_string()).or_insert_with(|| Value::from(ip));
    }
    http_log(level, msg, req, res, &extra);
}

/// `start_response(status, response_headers, exc_info=None)`: add the
/// mandatory HTTP headers and log the response (`[RES]`).
///
/// The WSGI callback receives the status string and the header list of the
/// application; the port receives the application's response — the status
/// and the headers are its fields already, and hyper serializes them (the
/// `self.h11response = h11response_cls(...)` dance is hyper's). The headers
/// are lowercased by the `http` crate, like the Python `start_response`
/// lowercases them for h11. The `ws` tests reuse it on the handshake
/// response, like `HTTPService::process_request` does.
pub(crate) fn start_response(
    response: http::Response<Body>,
    ip: Option<&str>,
    req: &http::request::Parts,
) -> http::Response<Body> {
    let (mut parts, body) = response.into_parts();

    // Add the mandatory HTTP headers
    match parts.headers.get(CONNECTION).and_then(|value| value.to_str().ok()) {
        Some(connection) => {
            if connection.eq_ignore_ascii_case("upgrade") {
                if parts.headers.get(UPGRADE).is_none() {
                    // Python raises ValueError; the request handling dies
                    // with the critical log of the caller
                    // (http_client_thread). The port logs the error and
                    // answers a bare 500 (see the status file).
                    log::error!("the Upgrade header is mandatory with Connection: upgrade");
                    return start_response_error();
                }
            } else if !connection.eq_ignore_ascii_case("close") {
                log::error!("invalid Connection header: {connection}");
                return start_response_error();
            }
        }
        None => {
            // One request per connection: the Python default.
            parts.headers.insert(CONNECTION, HeaderValue::from_static("close"));
        }
    }
    if parts.headers.get(SERVER).is_none() {
        parts.headers.insert(SERVER, SERVER_AGENT.clone());
    }
    if parts.headers.get(DATE).is_none() {
        // Python inserts the date at position 0; the HeaderMap of the port
        // has no positional insert (the wire order of hyper is its own).
        let date = http_date_now();
        parts.headers.insert(
            DATE,
            HeaderValue::from_str(&date).expect("the http date is a valid header value"),
        );
    }

    let res_parts = parts.clone();
    _log(loglevels::DEBUG, "[RES] ", ip, Some(req), Some(&res_parts), &Object::new());

    // The response body streams through the counting stream: the
    // `bytes_sent` of `process_request`, logged when the body is done (or
    // dropped — the client disconnect of the `except ConnectionError`
    // branch).
    let log = BodyLog { ip: ip.map(str::to_string), req: req.clone(), res: res_parts };
    let body = Body::new(CountingStream {
        inner: body.into_data_stream(),
        bytes_sent: 0,
        error: None,
        logged: false,
        log: Some(log),
    });
    http::Response::from_parts(parts, body)
}

/// The bare 500 of a failed `start_response` (the `ValueError` branches): a
/// response with the mandatory headers and an empty body, closed right after.
fn start_response_error() -> http::Response<Body> {
    http::Response::builder()
        .status(500)
        .header(DATE, http_date_now())
        .header(SERVER, SERVER_AGENT.clone())
        .header(CONNECTION, "close")
        .header(CONTENT_LENGTH, "0")
        .body(Body::empty())
        .expect("the 500 response builds")
}

/// The context of the final log line (the `self.h11request` /
/// `self.h11response` the Python `_log` reads after the body was sent).
struct BodyLog {
    ip: Option<String>,
    req: http::request::Parts,
    res: http::response::Parts,
}

/// The response body stream: counts the bytes the application produces
/// (the `bytes_sent` of `process_request` — the Python counts the chunks it
/// hands to `sendall`) and logs the request line when the body is done.
struct CountingStream {
    inner: axum::body::BodyDataStream,
    log: Option<BodyLog>,
    bytes_sent: u64,
    /// `exc_info`: the error of the body, when it failed
    /// (`except Exception as exc: exc_info = exc`).
    error: Option<String>,
    logged: bool,
}

impl CountingStream {
    /// The final log of `process_request`:
    ///
    /// ```python
    /// self._log(
    ///     logging.ERROR if exc_info else logging.INFO,
    ///     '',
    ///     exc_info=exc_info,
    ///     extra={
    ///         'http_response_body': bytes_sent,
    ///         'http_headers': (),  # already printed at [RES]
    ///     },
    /// )
    /// ```
    fn log_line(&mut self) {
        if self.logged {
            return;
        }
        self.logged = true;
        let Some(log) = &self.log else { return };
        // The `exc_info` of the Python log call: the error of the body is
        // logged before the line (the traceback stand-in).
        if let Some(error) = &self.error {
            log::error!("Error sending the response body: {error}");
        }
        let mut extra = Object::new();
        if let Some(ip) = &log.ip {
            extra.insert("remote_addr".into(), Value::from(ip.clone()));
        }
        extra.insert("http_response_body".into(), Value::from(self.bytes_sent as i64));
        extra.insert("http_headers".into(), Value::Tuple(Vec::new()));
        let level = if self.error.is_some() { loglevels::ERROR } else { loglevels::INFO };
        _log(level, "", log.ip.as_deref(), Some(&log.req), Some(&log.res), &extra);
    }
}

impl axum::body::HttpBody for CountingStream {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        match Pin::new(&mut this.inner).poll_frame(cx) {
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    this.bytes_sent += data.len() as u64;
                }
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(Some(Err(error))) => {
                if this.error.is_none() {
                    this.error = Some(format!("{error:?}"));
                }
                Poll::Ready(Some(Err(error)))
            }
            Poll::Ready(None) => {
                this.log_line();
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for CountingStream {
    fn drop(&mut self) {
        // `except ConnectionError: self.conn.send_failed()` — the client is
        // no longer connected while the body was being sent: the line logs
        // what was sent so far (at INFO, like the Python `ConnectionError`
        // branch — no exc_info).
        self.log_line();
    }
}

// ---------------------------------------------------------------------------
// The axum serving loop (the threaded-mode server)
// ---------------------------------------------------------------------------

/// Serve the application on the already-bound listener (docs/HTTP_DESIGN.md
/// §9): `axum::serve` over the fallback application service, every request
/// going through [`HTTPService::process_request`] (the per-request steps of
/// `HTTPSocket.process_request`). The service servers of odoo-service bind
/// `http_interface:http_port` and hand the listener over — the Python binds
/// in odoo/service/server.py, not in http/server.py. `axum::serve` serves
/// its connections with upgrades enabled (`serve_connection_with_upgrades`),
/// like [`HTTPSocket::process_request`] does on its own connections, so the
/// websockets of `crate::ws` work on both serving paths.
pub async fn serve(listener: TcpListener) -> io::Result<()> {
    let app = axum::Router::new().fallback_service(HTTPService::new(None));
    // The ConnectInfo extension carries the client address to the
    // application (`environ['REMOTE_ADDR']`).
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await
}

/// The per-database routing-map cache invalidation signal: the application
/// caches one routing map per database (the `ormcache` of
/// `ir.http.routing_map`, carried by router.rs) and the Python clears it
/// through the registry cache signaling when modules install, update or
/// uninstall. The cache lives on the application of unit http-routing (the
/// field is private there); the integrator adds
/// `Application::clear_routing_maps(db)` to router.rs, replaces this todo
/// with the call, and wires the registry signaling (units orm-*/service-*)
/// to this function.
pub fn clear_routing_maps(db: &str) {
    let _ = db;
    todo!(
        "TODO(port): per-db routing map invalidation — needs \
         Application::clear_routing_maps (router.rs, unit http-routing); \
         wire it to the registry cache signaling"
    );
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::HttpBody as _;
    use futures::future::poll_fn;
    use http_body_util::BodyExt;
    use hyper::rt::{Read as _, Write as _};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// The request parts of a test request.
    fn request_parts(method: &str, uri: &str, headers: &[(&str, &str)]) -> http::request::Parts {
        let mut builder = http::Request::builder().method(method).uri(uri);
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        builder.body(()).unwrap().into_parts().0
    }

    /// A test application response.
    fn app_response(status: u16, headers: &[(&str, &str)], body: &'static str) -> http::Response<Body> {
        let mut builder = http::Response::builder().status(status);
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        builder.body(Body::from(body)).unwrap()
    }

    // -----------------------------------------------------------------------
    // _verify_target / _verify_headers
    // -----------------------------------------------------------------------

    /// `_verify_target`: the origin-form targets pass, the absolute-form and
    /// the rest are the `RemoteProtocolError` of the Python code.
    #[test]
    fn test_verify_target() {
        for target in ["/", "/web/login", "/web/login?redirect=%2Fweb", "*"] {
            assert!(_verify_target(target).is_ok(), "{target}");
        }
        for target in
            ["http://example.com/web/login", "example.com/web/login", "example.com", ""]
        {
            let error = _verify_target(target).unwrap_err();
            assert_eq!(error.message, "target is not origin-form");
            assert_eq!(error.error_status_hint, 400);
        }
    }

    /// `_verify_headers`: both Content-Length and Transfer-Encoding is a
    /// protocol error, either alone passes.
    #[test]
    fn test_verify_headers() {
        let parts = request_parts("POST", "/", &[("content-length", "10")]);
        assert!(_verify_headers(&parts.headers).is_ok());
        let parts = request_parts("POST", "/", &[("transfer-encoding", "chunked")]);
        assert!(_verify_headers(&parts.headers).is_ok());
        let parts = request_parts(
            "POST",
            "/",
            &[("content-length", "10"), ("transfer-encoding", "chunked")],
        );
        let error = _verify_headers(&parts.headers).unwrap_err();
        assert_eq!(error.message, "can't use both Content-Length and Transfer-Encoding");
        assert_eq!(error.error_status_hint, 400);
    }

    /// `SERVER_SOFTWARE` / `SERVER_AGENT`: the odoo series, the bytes of the
    /// string.
    #[test]
    fn test_server_software() {
        let software: &str = &SERVER_SOFTWARE;
        assert!(software.starts_with(&format!("odoo/{}", odoo::release::SERIES)), "{software}");
        assert_eq!(SERVER_AGENT.as_bytes(), SERVER_SOFTWARE.as_bytes());
    }

    // -----------------------------------------------------------------------
    // protocol_error_response
    // -----------------------------------------------------------------------

    /// The 4xx response of the protocol-error path: the status hint, the
    /// date/server/connection/content-length headers, no body.
    #[tokio::test]
    async fn test_protocol_error_response() {
        let error = _verify_target("http://example.com/x").unwrap_err();
        let response = protocol_error_response(&error);
        assert_eq!(response.status(), 400);
        let headers = response.headers();
        assert_eq!(headers.get("server").unwrap().as_bytes(), SERVER_SOFTWARE.as_bytes());
        assert_eq!(headers.get("connection").unwrap(), "close");
        assert_eq!(headers.get("content-length").unwrap(), "0");
        assert!(headers.get("date").is_some());
        let bytes = BodyExt::collect(response.into_body()).await.unwrap().to_bytes();
        assert!(bytes.is_empty());
    }

    // -----------------------------------------------------------------------
    // start_response
    // -----------------------------------------------------------------------

    /// `start_response`: the mandatory headers are added when missing, the
    /// body passes through and the counting stream logged the line at the
    /// end.
    #[tokio::test]
    async fn test_start_response_mandatory_headers() {
        let req = request_parts("GET", "/web/login", &[]);

        let response = start_response(
            app_response(200, &[("content-type", "text/html; charset=utf-8")], "hello"),
            Some("127.0.0.1"),
            &req,
        );
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers().get("connection").unwrap(), "close");
        assert_eq!(response.headers().get("server").unwrap().as_bytes(), SERVER_SOFTWARE.as_bytes());
        assert!(response.headers().get("date").is_some());
        // the body passes through (the [RES] log consumed nothing)
        let bytes = BodyExt::collect(response.into_body()).await.unwrap().to_bytes();
        assert_eq!(&bytes[..], b"hello");

        // the headers the application set are kept
        let response = start_response(
            app_response(
                200,
                &[("connection", "close"), ("server", "unittest"), ("date", "Thu, 30 Apr 2026 16:18:06 GMT")],
                "",
            ),
            None,
            &req,
        );
        assert_eq!(response.headers().get("connection").unwrap(), "close");
        assert_eq!(response.headers().get("server").unwrap(), "unittest");
        assert_eq!(response.headers().get("date").unwrap(), "Thu, 30 Apr 2026 16:18:06 GMT");
    }

    /// The `Connection` checks of `start_response`: upgrade without an
    /// Upgrade header and the invalid values are the `ValueError` branches
    /// (a bare 500 in the port); close and a full upgrade pair are kept.
    #[tokio::test]
    async fn test_start_response_connection_checks() {
        let req = request_parts("GET", "/", &[]);

        // Connection: upgrade without Upgrade -> ValueError
        let response =
            start_response(app_response(200, &[("connection", "upgrade")], ""), None, &req);
        assert_eq!(response.status(), 500);
        assert_eq!(response.headers().get("connection").unwrap(), "close");

        // an invalid Connection value -> ValueError
        let response =
            start_response(app_response(200, &[("connection", "keep-alive")], ""), None, &req);
        assert_eq!(response.status(), 500);

        // Connection: close is kept as is
        let response = start_response(app_response(200, &[("connection", "close")], ""), None, &req);
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers().get("connection").unwrap(), "close");

        // the websocket upgrade pair is kept
        let response = start_response(
            app_response(200, &[("connection", "Upgrade"), ("upgrade", "websocket")], ""),
            None,
            &req,
        );
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers().get("connection").unwrap(), "Upgrade");
        assert_eq!(response.headers().get("upgrade").unwrap(), "websocket");
    }

    // -----------------------------------------------------------------------
    // CountingStream
    // -----------------------------------------------------------------------

    /// The counting stream counts the data frames and logs the line at the
    /// end of the body.
    #[tokio::test]
    async fn test_counting_stream_bytes_sent() {
        let mut stream = CountingStream {
            inner: Body::from("hello world").into_data_stream(),
            bytes_sent: 0,
            error: None,
            logged: false,
            log: None,
        };
        let mut received: Vec<Bytes> = Vec::new();
        poll_fn(|cx| loop {
            match Pin::new(&mut stream).poll_frame(cx) {
                Poll::Ready(Some(Ok(frame))) => {
                    received.push(frame.into_data().unwrap_or_default());
                }
                Poll::Ready(Some(Err(error))) => panic!("unexpected error: {error}"),
                Poll::Ready(None) => return Poll::Ready(()),
                Poll::Pending => return Poll::Pending,
            }
        })
        .await;
        let joined: Vec<u8> = received.iter().flat_map(|chunk| chunk.iter().copied()).collect();
        assert_eq!(joined, b"hello world");
        assert_eq!(stream.bytes_sent, 11);
        assert!(stream.logged);
    }

    /// An error in the body is remembered for the final log (the
    /// `except Exception` branch: the ERROR level line).
    #[tokio::test]
    async fn test_counting_stream_error() {
        let body = Body::from_stream(futures::stream::iter(vec![
            Ok::<Bytes, axum::Error>(Bytes::from_static(b"part")),
            Err(axum::Error::new(io::Error::new(io::ErrorKind::BrokenPipe, "broken"))),
        ]));
        let mut stream = CountingStream {
            inner: body.into_data_stream(),
            bytes_sent: 0,
            error: None,
            logged: false,
            log: None,
        };
        poll_fn(|cx| {
            while let Poll::Ready(Some(Ok(_))) = Pin::new(&mut stream).poll_frame(cx) {}
            Poll::Ready(())
        })
        .await;
        assert!(stream.error.is_some());
        assert!(!stream.logged);
        // dropping without the end logs the line (the ConnectionError branch)
        drop(stream);
    }

    // -----------------------------------------------------------------------
    // request_ip
    // -----------------------------------------------------------------------

    /// `request_ip`: the client address (`addr[0]`), replaced by the last
    /// `X-Forwarded-For` value in proxy mode with an X-Forwarded-Host header
    /// (the ProxyFix step of `_make_environ`).
    #[test]
    fn test_request_ip() {
        let peer: SocketAddr = "127.0.0.1:12345".parse().unwrap();
        let headers = HeaderMap::new();
        assert_eq!(request_ip(Some(peer), &headers, false).as_deref(), Some("127.0.0.1"));
        assert_eq!(request_ip(Some(peer), &headers, true).as_deref(), Some("127.0.0.1"));

        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-host", HeaderValue::from_static("example.com"));
        headers.insert("x-forwarded-for", HeaderValue::from_static("10.0.0.1, 10.0.0.2"));
        assert_eq!(request_ip(Some(peer), &headers, true).as_deref(), Some("10.0.0.2"));
        // without proxy_mode the client address stands
        assert_eq!(request_ip(Some(peer), &headers, false).as_deref(), Some("127.0.0.1"));

        // no peer address: the forwarded value still stands in proxy mode
        // (it is the client address), None otherwise (the `-` fallback of
        // the log line)
        assert_eq!(request_ip(None, &headers, true).as_deref(), Some("10.0.0.2"));
        assert!(request_ip(None, &HeaderMap::new(), true).is_none());
    }

    // -----------------------------------------------------------------------
    // SocketIo — the tokio adapter of hyper
    // -----------------------------------------------------------------------

    /// `SocketIo`: the prelude is handed to hyper before the socket reads,
    /// and the writes reach the socket.
    #[tokio::test]
    async fn test_socket_io_prelude_and_write() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mut client = TcpStream::connect(addr).await.unwrap();
        let (server, _) = listener.accept().await.unwrap();
        let mut io = SocketIo { io: server, prelude: Bytes::from_static(b"GE") };

        client.write_all(b"T /x HTTP/1.1\r\n").await.unwrap();

        // the first read returns the prelude alone
        let mut backing = [0u8; 64];
        let first = read_via_socket_io(&mut io, &mut backing).await;
        assert_eq!(first, b"GE");
        // the next read drains the socket
        let second = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            read_via_socket_io(&mut io, &mut backing),
        )
        .await
        .expect("the socket read resolved");
        assert!(second.starts_with(b"T /x HTTP/1.1"), "{second:?}");

        // a write reaches the client
        let n = poll_fn(|cx| Pin::new(&mut io).poll_write(cx, b"pong")).await.unwrap();
        assert_eq!(n, 4);
        let mut buffer = [0u8; 4];
        tokio::time::timeout(std::time::Duration::from_secs(5), client.read_exact(&mut buffer))
            .await
            .expect("the client read resolved")
            .unwrap();
        assert_eq!(&buffer, b"pong");
    }

    /// One `poll_read` of the `SocketIo` adapter.
    async fn read_via_socket_io<T: tokio::io::AsyncRead + Unpin>(
        io: &mut SocketIo<T>,
        backing: &mut [u8],
    ) -> Vec<u8> {
        poll_fn(|cx| {
            let mut read_buf = hyper::rt::ReadBuf::new(backing);
            let cursor = read_buf.unfilled();
            match Pin::new(&mut *io).poll_read(cx, cursor) {
                Poll::Ready(Ok(())) => Poll::Ready(Ok(read_buf.filled().to_vec())),
                Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
                Poll::Pending => Poll::Pending,
            }
        })
        .await
        .unwrap()
    }
}
