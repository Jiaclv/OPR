//! Port of `odoo/http/dispatcher.py` (unit: http-dispatch).

//! STATUS: not started.
//!
//! [`Dispatcher`] is the contract the request object of unit `http-core` is
//! built on (docs/HTTP_DESIGN.md §5): `Request` stores the
//! `Arc<dyn Dispatcher>` serving it. Unit `http-dispatch` ports the rest of
//! the file around it (`HttpDispatcher`, `JsonRPCDispatcher`, `Json2Dispatcher`,
//! `serialize_exception`, `conceal_debug_traceback`) and must keep the trait's
//! shape.

use std::future::Future;
use std::pin::Pin;

use odoo::prelude::*;

use crate::requestlib::Request;
use crate::response::Response;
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
    fn pre_dispatch<'a>(&'a self, req: &'a Request, rule: &'a Route, args: &'a RouteArgs) -> BoxedDispatch<'a, ()>;

    /// `dispatch(endpoint, args)`: extract the parameters from the request and
    /// call the controller.
    fn dispatch<'a>(&'a self, req: &'a Request, endpoint: &'a Route, args: RouteArgs) -> BoxedDispatch<'a, Response>;

    /// `post_dispatch(response)`: adjust the response (save the session, add
    /// the prepared headers, set the CSP).
    fn post_dispatch<'a>(&'a self, req: &'a Request, response: Response) -> BoxedDispatch<'a, Response>;

    /// `handle_error(exc)`: turn an error into a response.
    fn handle_error<'a>(&'a self, req: &'a Request, error: OdooError) -> BoxedDispatch<'a, Response>;
}
