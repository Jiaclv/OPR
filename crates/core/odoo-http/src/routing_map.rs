//! Port of `odoo/http/routing_map.py` (unit: http-routing).

//! STATUS: not started.
//!
//! The types below are the contract the request object of unit `http-core`
//! and the dispatchers of unit `http-dispatch` are built on (docs/HTTP_DESIGN.md
//! §3): `Request` stores the matched [`Route`]; a dispatcher hands it to the
//! route's [`Handler`]. Unit `http-routing` ports the rest of the file around
//! them (`route`, `_generate_routing_rules`, `_check_and_complete_route_definition`,
//! the path converters) and must keep their shape.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use indexmap::IndexMap;

use odoo::prelude::*;

use crate::requestlib::Request;
use crate::response::Response;

/// The args of a route handler call: the path arguments the routing rule
/// bound, and the query/form kwargs.
#[derive(Clone, Debug, Default)]
pub struct RouteArgs {
    /// The path arguments, bound by the routing map (`*args` of the Python
    /// handler).
    pub path: Object,
    /// The query/form kwargs (`**kw` of the Python handler).
    pub kwargs: Object,
}

/// The `type` of a route (`http.route(type=...)`): where the parameters come
/// from and how the result is serialized.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RouteType {
    /// A plain HTTP route.
    #[default]
    Http,
    /// `type='json'` / `'jsonrpc'`: the JSON-RPC dispatcher (`'json'` is a
    /// deprecated alias of `'jsonrpc'` since 19.0).
    JsonRpc,
    /// `type='json2'`: the newer JSON-2 dispatcher.
    Json2,
}

impl RouteType {
    /// The value as written in the decorator (`routing.get('type')`), with
    /// `'json'` read as `'jsonrpc'` as the decorator does; `None` for any
    /// other value (`@route(type=...) is not one of ...`).
    pub fn parse(value: &str) -> Option<RouteType> {
        match value {
            "http" => Some(RouteType::Http),
            "json" | "jsonrpc" => Some(RouteType::JsonRpc),
            "json2" => Some(RouteType::Json2),
            _ => None,
        }
    }

    /// The `routing_type` of the dispatcher serving this type of route.
    pub fn routing_type(&self) -> &'static str {
        match self {
            RouteType::Http => "http",
            RouteType::JsonRpc => "jsonrpc",
            RouteType::Json2 => "json2",
        }
    }
}

/// The authentication of a route (`http.route(auth=...)`). Addons may add
/// their own values (`im_livechat` adds `force_guest`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Auth {
    /// `auth='none'`: always active, even without a database.
    #[default]
    None,
    /// `auth='public'`: the shared public user when nobody is logged in.
    Public,
    /// `auth='user'`: a logged-in user, with their rights.
    User,
    /// `auth='bearer'`: an API token in the `Authorization` header
    /// (`bearer_scope` must be set).
    Bearer,
    /// An addon's own authentication method.
    Other(&'static str),
}

impl Auth {
    /// The value as written in the decorator (`routing.get('auth')`).
    pub fn as_str(&self) -> &'static str {
        match self {
            Auth::None => "none",
            Auth::Public => "public",
            Auth::User => "user",
            Auth::Bearer => "bearer",
            Auth::Other(name) => name,
        }
    }
}

/// `http.route(readonly=...)`: a flag, or a function of the route and its
/// arguments.
#[derive(Clone, Copy)]
pub enum Readonly {
    /// A fixed value.
    Fixed(bool),
    /// `callable(readonly)`: `readonly(controller, rule, args)`.
    Dynamic(fn(&Route, &RouteArgs) -> bool),
}

/// The future a route handler resolves to.
pub type BoxedHandler<'a> = Pin<Box<dyn Future<Output = OdooResult<Response>> + Send + 'a>>;

/// The controller method of a route — what the Python `Endpoint` wraps: it
/// receives the request (the Python global `request`) and its arguments.
pub type Handler = Arc<dyn for<'a> Fn(&'a Request, RouteArgs) -> BoxedHandler<'a> + Send + Sync>;

/// A route as the routing map serves it: the Python `Endpoint` of
/// `routing_map.py` (`rule.endpoint`), i.e. the controller method with the
/// merged `@route` arguments of the whole override chain.
#[derive(Clone)]
pub struct Route {
    /// The path served (`http.route(route)`); several paths become several
    /// routes.
    pub path: &'static str,
    /// The HTTP methods served (`methods`); empty means all of them.
    pub methods: &'static [&'static str],
    /// `type`.
    pub type_: RouteType,
    /// `auth`.
    pub auth: Auth,
    /// `csrf`: `None` is the default of the type (enforced for `http`, not
    /// for `jsonrpc`).
    pub csrf: Option<bool>,
    /// `readonly`.
    pub readonly: Readonly,
    /// `save_session`: `None` is the default (`false` for `auth='bearer'`,
    /// `true` otherwise).
    pub save_session: Option<bool>,
    /// `cors`: the `Access-Control-Allow-Origin` value.
    pub cors: Option<&'static str>,
    /// The remaining `**routing` of the decorator, as written there
    /// (`bearer_scope`, `captcha`, `handle_params_access_error`, ...).
    pub routing: IndexMap<String, Value>,
    /// The controller method.
    pub handler: Handler,
}

impl Route {
    /// The routes of the decorator as a dynamic mapping (`rule.endpoint.routing`
    /// in Python), for logging and error messages.
    pub fn routing_dict(&self) -> Object {
        let mut routing = self.routing.clone();
        routing.insert("routes".into(), Value::from(vec![self.path]));
        routing.insert("methods".into(), Value::from(self.methods.iter().map(|m| m.to_string()).collect::<Vec<_>>()));
        routing.insert("type".into(), Value::from(self.type_.routing_type()));
        routing.insert("auth".into(), Value::from(self.auth.as_str()));
        if let Some(cors) = self.cors {
            routing.insert("cors".into(), Value::from(cors));
        }
        if let Some(csrf) = self.csrf {
            routing.insert("csrf".into(), Value::from(csrf));
        }
        routing
    }
}
