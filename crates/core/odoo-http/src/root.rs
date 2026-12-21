//! Port of `odoo/http/__init__.py` (unit: http-core).
//!
//! The Python file initializes the global `request` (a `werkzeug.local`
//! `LocalProxy` over the `request_var` `contextvars.ContextVar`), then
//! re-exports the package's types. The port uses a tokio task-local set at
//! the door of the application (`with_request`), so a ported controller reads
//! `request().env()` exactly where the Python reads `request.env`
//! (docs/HTTP_DESIGN.md §2).
//!
//! Note: the Python `__init__.py` also re-exports `Controller` and `route`
//! from `routing_map` and the sub-modules `dispatcher`, `geoip`, `retrying`,
//! `router`, `server`, `session`, `stream`; those live in other porting units
//! and are re-exported by the integrator (see the status file).

use std::future::Future;

// The request context variable (`request_var = contextvars.ContextVar('request')`).
tokio::task_local! {
    pub static REQUEST_VAR: crate::requestlib::Request;
}

/// Re-exports of the package's types (`from .response import Response`,
/// `from .requestlib import Request`, ...).
pub use crate::requestlib::{
    borrow_request, fragment_to_query_string, is_cors_preflight, HttpRequest, Request,
};
pub use crate::response::{EndpointResult, FutureResponse, Response};
pub use crate::session::Session;
pub use crate::stream::Stream;

/// `ContextVar.run(...)` / the WSGI application's door: set the request for
/// the whole call tree of the future.
pub async fn with_request<F>(request: crate::requestlib::Request, f: F) -> F::Output
where
    F: Future,
{
    REQUEST_VAR.scope(request, f).await
}

/// `request`: the current request. Panics outside a request, like reading
/// `odoo.http.request` outside of a worker thread.
pub fn request() -> crate::requestlib::Request {
    request_opt().expect("request not bound")
}

/// The current request, when there is one (`request_var.get()` returning
/// nothing — the Python proxy raises its `unbound_message` instead).
pub fn request_opt() -> Option<crate::requestlib::Request> {
    REQUEST_VAR.try_with(|r| r.clone()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::requestlib::HttpRequest;

    fn dummy_request(path: &str) -> Request {
        let http = http::Request::builder()
            .method(http::Method::GET)
            .uri(path)
            .body(bytes::Bytes::new())
            .unwrap();
        Request::new(HttpRequest::new(http, None))
    }

    /// `request()` resolves inside `with_request` and is unbound outside,
    /// like the werkzeug `LocalProxy` (unbound message).
    #[tokio::test]
    async fn test_request_task_local() {
        assert!(request_opt().is_none());
        let req = dummy_request("/web/login");
        with_request(req, async {
            let current = request();
            assert_eq!(current.path(), "/web/login");
            // the same request object is handed to the whole call tree
            assert!(request_opt().is_some());
        })
        .await;
        assert!(request_opt().is_none());
    }

    /// `borrow_request()` returns the current request.
    #[tokio::test]
    async fn test_borrow_request() {
        let req = dummy_request("/x");
        with_request(req, async {
            assert_eq!(borrow_request().unwrap().path(), "/x");
        })
        .await;
        assert!(borrow_request().is_none());
    }
}
