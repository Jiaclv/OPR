//! Websocket protocol upgrades (docs/HTTP_DESIGN.md §8/§9).
//!
//! `odoo/http` has no websocket module of its own: the upgrade is plain
//! HTTP. `addons/bus/controllers/websocket.py` routes `/websocket` to
//! `WebsocketConnectionHandler.open_connection` (`addons/bus/websocket.py:834-876`),
//! which validates the handshake (922-954), answers
//! `Response(status=101, headers={'Upgrade': 'websocket', 'Connection':
//! 'Upgrade', 'Sec-WebSocket-Accept': ...})` (879-899) and registers with
//! `response.call_on_close(...)` the call that serves the websocket session
//! on the raw connection the WSGI server put in the environ
//! (`environ['socket']`, http/server.py:165; bus websocket.py:853). The
//! frames are sent and received by the `Websocket` class of the bus addon
//! (bus websocket.py:194) on that socket.
//!
//! The port does the same over hyper 1: the handler computes the handshake
//! headers, then returns [`upgrade_response`](`upgrade_response()`) — the
//! 101 [`Response`] plus the callback to run once the connection is
//! upgraded. The server keeps the connection alive after the 101 head
//! (`with_upgrades()` on the hyper connections of `server.rs`, the
//! `h11.SWITCHED_PROTOCOL` branch of `HTTPSocket.process_request`,
//! server.py:263-278), hyper hands the raw connection over
//! (`hyper::upgrade::on`) and the callback runs with an [`UpgradedStream`]
//! in its own task. The bytes hyper read ahead of the handshake (the
//! `odoo.trailing_data` prelude of the Python code, server.py:166) are
//! replayed first by the upgraded stream, so the callback needs no prelude
//! argument.
//!
//! Usage (the shape of the bus addon's `open_connection`,
//! bus websocket.py:834-876):
//!
//! ```ignore
//! // `_get_handshake_response` (bus websocket.py:879-899): the caller
//! // validates the handshake and computes the accept header — RFC 6455
//! // 4.2.2: base64(sha1(sec-websocket-key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11")).
//! let mut headers = HeaderMap::new();
//! headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
//! headers.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
//! headers.insert(header::SEC_WEBSOCKET_ACCEPT, accept_value.try_into()?);
//! let response = odoo_http::ws::upgrade_response(headers, Arc::new(move |stream| {
//!     // `response.call_on_close(lambda: cls._serve_forever(Websocket(socket, ...)))`
//!     Box::pin(async move { Websocket::new(stream, db, version).serve_forever().await })
//! }))?;
//! // save the session like websocket.py:866-867, then return the response
//! ```

use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use axum::extract::ConnectInfo;
use futures::future::BoxFuture;
use http::header::CONTENT_TYPE;
use http::HeaderMap;
use hyper::rt::{Read as _, Write as _};
use tokio::io::ReadBuf as TokioReadBuf;

use odoo::prelude::*;

use crate::response::{Response, ResponseBody};
use crate::root;

/// The upgraded connection (`environ['socket']` of the Python code, passed
/// to `Websocket`): the raw client connection hyper used for the HTTP
/// exchange, handed over after the 101 head was sent. It is a byte pipe —
/// the websocket frames are sent and received over it with the usual async
/// read/write calls — and the bytes hyper already read before the upgrade
/// (the Python `prelude` of `Websocket`) are replayed first.
#[derive(Debug)]
pub struct UpgradedStream {
    /// The connection hyper upgraded (`hyper::upgrade::Upgraded`).
    io: hyper::upgrade::Upgraded,
    /// The peer address (`socket.getpeername()` / `HTTPSocket.addr`).
    peer: Option<SocketAddr>,
}

impl UpgradedStream {
    /// The client address (`getpeername()`), when the serving path knows it.
    pub fn peer(&self) -> Option<SocketAddr> {
        self.peer
    }
}

/// The callback to run with the upgraded stream (the
/// `response.call_on_close(lambda: cls._serve_forever(...))` of
/// `open_connection`, bus websocket.py:856-863 — the port runs it in its own
/// task instead of in the connection thread).
pub type OnUpgrade = Arc<dyn Fn(UpgradedStream) -> BoxFuture<'static, ()> + Send + Sync>;

/// The websocket handshake response (`WebsocketConnectionHandler
/// ._get_handshake_response` + `response.call_on_close(...)`, bus
/// websocket.py:852-868): a 101 `Response` carrying the handshake headers
/// the caller computed, and the callback to run with the upgraded stream
/// once the head was sent.
///
/// - `headers`: the handshake headers — `Upgrade`, `Connection` and
///   `Sec-WebSocket-Accept`, computed by the caller like the Python
///   `_get_handshake_response` does (RFC 6455 4.2.2:
///   `base64(sha1(sec-websocket-key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"))`).
/// - `on_upgrade`: run with the [`UpgradedStream`] in its own task, after
///   hyper wrote the 101 head (the `wsgi_response.close()` of the
///   `SWITCHED_PROTOCOL` branch, server.py:275-276). A failed upgrade (the
///   client hung up, the response did not go out as 101) ends the task with
///   a warning.
///
/// Errors stand for the Python `KeyError` on `environ['socket']`, re-raised
/// as `RuntimeError` (bus websocket.py:869-871): this request has no
/// upgradeable connection behind it — it did not ask for the upgrade, or the
/// connection does not support it.
pub fn upgrade_response(headers: HeaderMap, on_upgrade: OnUpgrade) -> OdooResult<Response> {
    let pending = pending_upgrade().ok_or_else(|| {
        OdooError::internal(
            "Couldn't bind the websocket: the connection has no pending protocol upgrade \
             (the request carries no Upgrade, or the connection does not support upgrades)",
        )
    })?;
    let peer = peer_addr();
    tokio::spawn(async move {
        match pending.await {
            Ok(upgraded) => on_upgrade(UpgradedStream { io: upgraded, peer }).await,
            Err(error) => log::warn!("the websocket upgrade did not complete: {error}"),
        }
    });
    Ok(switching_protocols_response(headers))
}

/// The plain 101 response (`Response(status=101, headers={...})` of
/// `_get_handshake_response`, bus websocket.py:895-899). The default
/// content-type of [`Response::with`] is removed: an upgrade response
/// carries only the handshake headers the caller gave.
fn switching_protocols_response(headers: HeaderMap) -> Response {
    let mut response = Response::with(ResponseBody::Empty, 101, headers);
    response.headers_mut().remove(CONTENT_TYPE);
    response
}

/// `environ['socket']`: the pending upgrade of the current request. hyper
/// put the receiver in the request extensions when the client asked for the
/// upgrade (`Connection: upgrade` + `Upgrade`); the port reads it from the
/// raw request kept on the task-local `request`.
fn pending_upgrade() -> Option<hyper::upgrade::OnUpgrade> {
    root::request_opt().and_then(|request| {
        request.httprequest().extensions().get::<hyper::upgrade::OnUpgrade>().cloned()
    })
}

/// The peer address of the current request (the `ConnectInfo` extension, the
/// `REMOTE_ADDR` of the environ — inserted by the serving paths of
/// server.rs).
fn peer_addr() -> Option<SocketAddr> {
    root::request_opt().and_then(|request| {
        request.httprequest().extensions().get::<ConnectInfo<SocketAddr>>().map(|info| info.0)
    })
}

// ---------------------------------------------------------------------------
// The tokio adapter of the upgraded connection
// ---------------------------------------------------------------------------

impl tokio::io::AsyncRead for UpgradedStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut TokioReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let filled = {
            // SAFETY: the unfilled part of the tokio buffer is not
            // initialized yet — exactly what hyper's `ReadBuf::uninit`
            // wants. hyper fills through its cursor and `filled()` tracks
            // the initialization; the tokio buffer is advanced with that
            // count only (the dance of the SocketIo adapter of server.rs,
            // in the other direction).
            let slice = unsafe { buf.unfilled_mut() };
            let mut read_buf = hyper::rt::ReadBuf::uninit(slice);
            match Pin::new(&mut this.io).poll_read(cx, read_buf.unfilled()) {
                Poll::Ready(Ok(())) => read_buf.filled().len(),
                Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                Poll::Pending => return Poll::Pending,
            }
        };
        buf.advance(filled);
        Poll::Ready(Ok(()))
    }
}

impl tokio::io::AsyncWrite for UpgradedStream {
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
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    use axum::body::Body;
    use axum::response::IntoResponse as _;
    use base64::Engine as _;
    use http::header::{CONNECTION, SEC_WEBSOCKET_ACCEPT, UPGRADE};
    use http::HeaderValue;
    use http_body_util::BodyExt;
    use hyper::body::Incoming;
    use hyper::server::conn::http1;
    use sha1::{Digest, Sha1};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    use crate::requestlib::Request;
    use crate::server::{start_response, SocketIo};

    /// The `_HANDSHAKE_GUID` of the bus addon (RFC 6455 4.2.2), used by the
    /// tests to compute the expected `Sec-WebSocket-Accept` value.
    const HANDSHAKE_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

    /// `base64(sha1(key + GUID))`: the accept header of `_get_handshake_response`.
    fn compute_accept(key: &str) -> String {
        let mut hasher = Sha1::new();
        hasher.update(format!("{key}{HANDSHAKE_GUID}"));
        base64::engine::general_purpose::STANDARD.encode(hasher.finalize())
    }

    /// A callback doing nothing (the `BoxFuture` closure shape of `OnUpgrade`).
    fn noop_callback() -> OnUpgrade {
        Arc::new(|_stream| Box::pin(async {}))
    }

    /// A request with no extensions (no pending upgrade, no peer address).
    fn plain_request() -> Request {
        Request::from_http(
            http::Request::builder().method("GET").uri("/websocket").body(bytes::Bytes::new()).unwrap(),
            None,
        )
    }

    // -----------------------------------------------------------------------
    // switching_protocols_response
    // -----------------------------------------------------------------------

    /// The 101 response: the status, the handshake headers kept as given, no
    /// default content-type, an empty body.
    #[test]
    fn test_switching_protocols_response() {
        let mut headers = HeaderMap::new();
        headers.insert(UPGRADE, HeaderValue::from_static("websocket"));
        headers.insert(CONNECTION, HeaderValue::from_static("Upgrade"));
        headers.insert(SEC_WEBSOCKET_ACCEPT, HeaderValue::from_static("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));
        let response = switching_protocols_response(headers);
        assert_eq!(response.status(), 101);
        assert_eq!(response.headers().get(UPGRADE).unwrap(), "websocket");
        assert_eq!(response.headers().get(CONNECTION).unwrap(), "Upgrade");
        assert_eq!(response.headers().get(SEC_WEBSOCKET_ACCEPT).unwrap(), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
        // no content-type on a handshake response
        assert!(response.headers().get(CONTENT_TYPE).is_none());
        // an empty body, like `Response(status=101)` in Python
        assert!(response.data().is_none());
    }

    // -----------------------------------------------------------------------
    // upgrade_response — the pending-upgrade requirement
    // -----------------------------------------------------------------------

    /// Without a pending upgrade (no `OnUpgrade` extension on the request),
    /// the Python `KeyError` on `environ['socket']` (re-raised as
    /// `RuntimeError`) becomes an error; the same outside of a request.
    #[tokio::test]
    async fn test_upgrade_response_requires_pending_upgrade() {
        root::with_request(plain_request(), async {
            let error = upgrade_response(HeaderMap::new(), noop_callback()).unwrap_err();
            assert!(error.to_string().contains("no pending protocol upgrade"), "{error}");
        })
        .await;
        let error = upgrade_response(HeaderMap::new(), noop_callback()).unwrap_err();
        assert!(error.to_string().contains("no pending protocol upgrade"), "{error}");
    }

    // -----------------------------------------------------------------------
    // The full handshake over a hyper connection
    // -----------------------------------------------------------------------

    /// The callback of the e2e test: echo every chunk back until the client
    /// hangs up, then record the end (and the peer address the stream
    /// carries, like the Python `Websocket` keeps `socket`).
    async fn echo_until_eof(mut stream: UpgradedStream, peers: Arc<futures::lock::Mutex<Option<SocketAddr>>>, done: Arc<AtomicBool>) {
        *peers.lock().await = stream.peer();
        let mut buffer = [0u8; 64];
        loop {
            match stream.read(&mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if stream.write_all(&buffer[..n]).await.is_err() {
                        break;
                    }
                    let _ = stream.flush().await;
                }
            }
        }
        done.store(true, Ordering::SeqCst);
    }

    /// The stub application of the e2e test: the slice of
    /// `HTTPService::process_request` the upgrade needs — the peer address
    /// into the request extensions (`environ['REMOTE_ADDR']`), the
    /// task-local request around the handler, `start_response` on its
    /// response. The full `Application` is not usable in this unit
    /// (`post_dispatch` is a `todo!` until the http units integrate).
    struct HandshakeService {
        /// The accepted peer address (`HTTPSocket.addr`), inserted into the
        /// request extensions by `call`.
        peer: SocketAddr,
        /// The expected accept header value.
        accept: &'static str,
        /// The peer addresses the callbacks saw.
        peers: Arc<futures::lock::Mutex<Option<SocketAddr>>>,
        /// Set when the callback ended (the client hung up).
        done: Arc<AtomicBool>,
    }

    impl hyper::service::Service<http::Request<Incoming>> for HandshakeService {
        type Response = http::Response<Body>;
        type Error = std::convert::Infallible;
        type Future =
            Pin<Box<dyn std::future::Future<Output = Result<Self::Response, Self::Error>> + Send>>;

        fn call(&self, request: http::Request<Incoming>) -> Self::Future {
            let peer = self.peer;
            let accept = self.accept;
            let peers = self.peers.clone();
            let done = self.done.clone();
            Box::pin(async move {
                let (mut parts, body) = request.into_parts();
                // `environ['REMOTE_ADDR'] = self.addr[0]`: the peer address
                // into the request extensions (the ConnectInfo the serving
                // paths of server.rs insert).
                parts.extensions.insert(ConnectInfo(peer));
                let req_parts = parts.clone();
                let bytes = BodyExt::collect(body).await.expect("the handshake body").to_bytes();
                let http_request = http::Request::from_parts(parts, bytes);
                let request = Request::from_http(http_request, None);
                let response = root::with_request(request, async {
                    // `_get_handshake_response` (bus websocket.py:879-899)
                    let mut headers = HeaderMap::new();
                    headers.insert(UPGRADE, HeaderValue::from_static("websocket"));
                    headers.insert(CONNECTION, HeaderValue::from_static("Upgrade"));
                    headers.insert(SEC_WEBSOCKET_ACCEPT, HeaderValue::from_static(accept));
                    upgrade_response(headers, Arc::new(move |stream| {
                        Box::pin(echo_until_eof(stream, peers.clone(), done.clone()))
                    }))
                    .expect("the handshake upgrade binds")
                })
                .await;
                Ok(start_response(response.into_response(), None, &req_parts))
            })
        }
    }

    /// The RFC 6455 handshake and the echo session over the upgraded stream:
    /// a 101 with the right `Sec-WebSocket-Accept`, then the callback talks
    /// to the client over the raw connection (`environ['socket']`).
    #[tokio::test]
    async fn test_websocket_handshake_and_echo() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let accept: &'static str =
            Box::leak(compute_accept("dGhlIHNhbXBsZSBub25jZQ==").into_boxed_str());
        let peers: Arc<futures::lock::Mutex<Option<SocketAddr>>> = Arc::default();
        let done = Arc::new(AtomicBool::new(false));

        // The server side: one hyper http1 connection over the accepted
        // socket, with upgrades enabled like `HTTPSocket::process_request`
        // (the accepted client address goes to the service, as `HTTPSocket`
        // carries `addr`).
        let peers_for_server = peers.clone();
        let done_for_server = done.clone();
        tokio::spawn(async move {
            let (sock, peer) = listener.accept().await.unwrap();
            let service =
                HandshakeService { peer, accept, peers: peers_for_server, done: done_for_server };
            let _ = http1::Builder::new()
                .serve_connection(SocketIo::plain(sock), service)
                .with_upgrades()
                .await;
        });

        // The client: the raw handshake request of a websocket client.
        let mut client = TcpStream::connect(addr).await.unwrap();
        let client_addr = client.local_addr().unwrap();
        let request = "GET /websocket HTTP/1.1\r\n\
             Host: example.com\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n";
        client.write_all(request.as_bytes()).await.unwrap();

        // The head: 101 and the accept value of `_get_handshake_response`.
        let head = read_http_head(&mut client).await;
        assert!(head.starts_with("HTTP/1.1 101"), "{head}");
        let expected_accept = "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="; // RFC 6455 4.2.2 example
        assert_eq!(compute_accept("dGhlIHNhbXBsZSBub25jZQ=="), expected_accept);
        assert!(head.contains(&format!("sec-websocket-accept: {expected_accept}")), "{head}");

        // The upgraded stream echoes back (raw bytes — the websocket frames
        // are the bus addon's job).
        client.write_all(b"ping").await.unwrap();
        let mut buffer = [0u8; 4];
        tokio::time::timeout(std::time::Duration::from_secs(5), client.read_exact(&mut buffer))
            .await
            .expect("the first echo arrives")
            .unwrap();
        assert_eq!(&buffer, b"ping");
        client.write_all(b"pong").await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), client.read_exact(&mut buffer))
            .await
            .expect("the second echo arrives")
            .unwrap();
        assert_eq!(&buffer, b"pong");

        // Hanging up ends the callback (`_serve_forever` returns).
        client.shutdown().await.unwrap();
        wait_for(&done).await;
        let peer_seen = peers.lock().await.clone();
        assert_eq!(peer_seen, Some(client_addr));
    }

    /// Read until the end of the HTTP head (the blank line).
    async fn read_http_head(client: &mut TcpStream) -> String {
        let mut head = Vec::new();
        let mut chunk = [0u8; 256];
        loop {
            let n = tokio::time::timeout(std::time::Duration::from_secs(5), client.read(&mut chunk))
                .await
                .expect("the handshake response arrives")
                .unwrap();
            assert!(n > 0, "connection closed before the head was complete");
            head.extend_from_slice(&chunk[..n]);
            if head.windows(4).any(|window| window == b"\r\n\r\n") {
                break;
            }
        }
        String::from_utf8(head).expect("the head is ascii")
    }

    /// Wait until the flag is set (the callback ended).
    async fn wait_for(flag: &AtomicBool) {
        for _ in 0..200 {
            if flag.load(Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        panic!("the upgrade callback did not end");
    }
}
