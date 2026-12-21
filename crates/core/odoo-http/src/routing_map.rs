//! Port of `odoo/http/routing_map.py` (unit: http-routing).
//!
//! The types below are the contract the request object of unit `http-core`
//! and the dispatchers of unit `http-dispatch` are built on (docs/HTTP_DESIGN.md
//! §3): `Request` stores the matched [`Route`]; a dispatcher hands it to the
//! route's [`Handler`].
//!
//! The rest of the file ports the Python module: `ROUTING_KEYS`, the
//! `Controller` registry (Python uses class inheritance and
//! `children_classes`; the port keeps the controllers as data — the routes of
//! every addon grouped by module name), the `route` decorator (a builder
//! function plus the [`http_route!`](crate::http_route) macro), the merging
//! of the `@route` arguments along a controller's override chain
//! (`_check_and_complete_route_definition`, `_generate_routing_rules`) and
//! the rule table with its path converters (the werkzeug `Map`/`Rule`/
//! `BaseConverter`, in the [`rules`] and [`converters`] submodules).

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock, RwLock};

use indexmap::IndexMap;

use odoo::prelude::*;

use crate::requestlib::Request;
use crate::response::Response;

// The submodules are declared with an explicit path: the unit crates include
// this file through a `#[path]` attribute, and the child modules of such a
// module resolve as siblings of the file, not in a `routing_map/` directory.
#[path = "routing_map/converters.rs"]
pub mod converters;
#[path = "routing_map/macros.rs"]
mod macros;
#[path = "routing_map/rules.rs"]
pub mod rules;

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

    /// `Auth(value)` for the values the decorators write; an unknown value is
    /// an addon's own authentication method.
    pub fn parse(value: &str) -> Auth {
        match value {
            "none" => Auth::None,
            "public" => Auth::Public,
            "user" => Auth::User,
            "bearer" => Auth::Bearer,
            other => Auth::Other(Box::leak(other.to_string().into_boxed_str())),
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

impl std::fmt::Debug for Readonly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Readonly::Fixed(value) => write!(f, "Fixed({value})"),
            Readonly::Dynamic(_) => f.write_str("Dynamic(..)"),
        }
    }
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
    /// (`bearer_scope`, `captcha`, `handle_params_access_error`, ...). The
    /// routes built by [`route`] and by the routing map merge also keep the
    /// standard routing keys here (`routes`, `methods`, `type`, `auth`,
    /// `csrf`, `save_session`, `cors`, `readonly`), like the Python
    /// `endpoint.routing` does — the rule table reads them from this mapping.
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

// ---------------------------------------------------------------------------
// ROUTING_KEYS
// ---------------------------------------------------------------------------

/// The @route arguments to propagate from the decorated method to the routing
/// rule (`ROUTING_KEYS`).
pub const ROUTING_KEYS: &[&str] = &[
    "alias",
    "build_only",
    "defaults",
    "host",
    "methods",
    "redirect_to",
    "strict_slashes",
    "subdomain",
    "websocket",
];

/// `submap(endpoint.routing, ROUTING_KEYS)` (odoo.tools.misc.submap): the
/// subset of the routing mapping the rule table uses.
pub fn submap_routing_keys(routing: &Object) -> Object {
    ROUTING_KEYS
        .iter()
        .filter_map(|key| routing.get(*key).map(|value| (key.to_string(), value.clone())))
        .collect()
}

// ---------------------------------------------------------------------------
// Controller
// ---------------------------------------------------------------------------

/// `Controller.children_classes`: the routes of every controller, indexed by
/// the module that defined them (`''` for the controllers defined outside of
/// the odoo addons, which are outside of the inheritance/extension mechanism).
///
/// Python discovers the controller classes at import time
/// (`__init_subclass__`); the port's addons declare their routes as data and
/// register them here at server start (`Controller.register(module, routes)`).
static CHILDREN_CLASSES: OnceLock<RwLock<IndexMap<String, Vec<Route>>>> = OnceLock::new();

/// Class mixin that provide module controllers the ability to serve content
/// over http and to be extended in child modules.
///
/// Like models, controllers can be extended by other modules. The extension
/// mechanism is different because controllers can work in a database-free
/// environment and therefore cannot use a `Registry`.
///
/// To *override* a controller, an addon re-declares the routes it overrides
/// (the decorators of all methods are combined: if the overriding method's
/// decorator has no argument all previous ones will be kept, any provided
/// argument will override previously defined ones — that is what
/// [`_check_and_complete_route_definition`] and [`generate_routing_rules`]
/// implement).
///
/// Python uses class inheritance and `children_classes`; the port keeps the
/// controllers as data: the [`Route`]s of every addon, grouped by module name.
pub struct Controller;

impl Controller {
    /// `__init_subclass__`: `Controller.children_classes[module].append(cls)`
    /// — an addon registers the routes of its controllers for `module`
    /// (`''` for the controllers defined outside of the addons).
    pub fn register(module: &str, routes: Vec<Route>) {
        let lock = CHILDREN_CLASSES.get_or_init(|| RwLock::new(IndexMap::new()));
        lock.write().expect("children_classes lock").entry(module.to_string()).or_default().extend(routes);
    }

    /// `Controller.children_classes`: the routes indexed by module (a
    /// snapshot).
    pub fn children_classes() -> IndexMap<String, Vec<Route>> {
        match CHILDREN_CLASSES.get() {
            Some(lock) => lock.read().expect("children_classes lock").clone(),
            None => IndexMap::new(),
        }
    }

    /// `Controller.env`: `request.env if request else None`.
    pub fn env() -> Option<odoo_orm::environments::Environment> {
        crate::root::request_opt().and_then(|req| req.env().ok())
    }
}

// ---------------------------------------------------------------------------
// The route decorator
// ---------------------------------------------------------------------------

/// `route(readonly=callable)`: the type of a callable readonly (a function is
/// not a `Value`, so it lives in [`RoutingOpts::readonly_fn`]).
pub type ReadonlyDyn = fn(&Route, &RouteArgs) -> bool;

/// One value of the `@route(...)` options, as the `http_route!` macro passes
/// them (`type = "jsonrpc"`, `methods = ["GET"]`, `csrf = false`, ...).
#[derive(Clone, Debug)]
pub enum OptValue {
    /// A string value (`type`, `auth`, `cors`, `bearer_scope`, ...).
    Str(&'static str),
    /// A boolean (`csrf`, `save_session`, `readonly`, ...).
    Bool(bool),
    /// An integer value of the remaining `**routing`.
    Int(i64),
    /// A float value of the remaining `**routing`.
    Float(f64),
    /// A list of method names (`methods`, or the deprecated `method`).
    Methods(Vec<&'static str>),
    /// Any other value of the remaining `**routing` (`captcha`, ...).
    Value(Value),
    /// A callable `readonly`.
    ReadonlyFn(ReadonlyDyn),
}

impl OptValue {
    /// The value as a `Value` (for the routing mapping); a callable readonly
    /// has none (it lives in [`RoutingOpts::readonly_fn`]).
    fn to_value(&self) -> Value {
        match self {
            OptValue::Str(value) => Value::from(*value),
            OptValue::Bool(value) => Value::from(*value),
            OptValue::Int(value) => Value::from(*value),
            OptValue::Float(value) => Value::from(*value),
            OptValue::Methods(values) => {
                Value::from(values.iter().map(|value| value.to_string()).collect::<Vec<_>>())
            }
            OptValue::Value(value) => value.clone(),
            OptValue::ReadonlyFn(_) => null,
        }
    }
}

impl From<&'static str> for OptValue {
    fn from(value: &'static str) -> OptValue {
        OptValue::Str(value)
    }
}

impl From<bool> for OptValue {
    fn from(value: bool) -> OptValue {
        OptValue::Bool(value)
    }
}

impl From<i64> for OptValue {
    fn from(value: i64) -> OptValue {
        OptValue::Int(value)
    }
}

impl From<f64> for OptValue {
    fn from(value: f64) -> OptValue {
        OptValue::Float(value)
    }
}

impl From<Value> for OptValue {
    fn from(value: Value) -> OptValue {
        OptValue::Value(value)
    }
}

impl From<&'static [&'static str]> for OptValue {
    fn from(value: &'static [&'static str]) -> OptValue {
        OptValue::Methods(value.to_vec())
    }
}

impl<const N: usize> From<[&'static str; N]> for OptValue {
    fn from(value: [&'static str; N]) -> OptValue {
        OptValue::Methods(value.to_vec())
    }
}

impl From<ReadonlyDyn> for OptValue {
    fn from(value: ReadonlyDyn) -> OptValue {
        OptValue::ReadonlyFn(value)
    }
}

/// The arguments of the `route` decorator (`RoutingOpts` in the Python file):
/// the routing mapping the decorator builds, plus the values a Rust
/// `Value` cannot hold.
///
/// Python decorates with keyword arguments; the port builds the mapping with
/// [`RoutingOpts::set_option`] (the `http_route!` macro does it from the
/// `@route(...)` clause) and [`route`] sanitizes it exactly like the
/// decorator does.
#[derive(Clone, Debug, Default)]
pub struct RoutingOpts {
    /// The routing mapping (`routing`): `'type'`, `'auth'`, `'methods'`,
    /// `'csrf'`, `'save_session'`, `'readonly'` and the remaining
    /// `**routing` (`bearer_scope`, `captcha`, ...). `'routes'` is added by
    /// [`route`].
    pub routing: Object,
    /// `cors` (`Option<&'static str>` on the [`Route`]).
    pub cors: Option<&'static str>,
    /// `readonly` when it is a callable.
    pub readonly_fn: Option<ReadonlyDyn>,
    /// The `<function module.name>` display name the warnings use (set by the
    /// `http_route!` macro; Python reads `endpoint.__module__`).
    pub function: Option<&'static str>,
}

impl RoutingOpts {
    /// `routing = {}`.
    pub fn new() -> RoutingOpts {
        RoutingOpts::default()
    }

    /// `routing[key] = value` for one decorator argument.
    pub fn set_option(mut self, key: &'static str, value: impl Into<OptValue>) -> RoutingOpts {
        let value = value.into();
        match (key, &value) {
            // `cors` is also a typed field of the Route
            ("cors", OptValue::Str(cors)) => {
                self.cors = Some(cors);
                self.routing.insert("cors".into(), value.to_value());
            }
            // a callable readonly cannot live in the mapping
            ("readonly", OptValue::ReadonlyFn(readonly)) => {
                self.readonly_fn = Some(*readonly);
            }
            (_, OptValue::ReadonlyFn(_)) => {
                log::warn!("@route({key}=...) takes a callable, which is only supported for 'readonly'");
            }
            _ => {
                self.routing.insert(key.to_string(), value.to_value());
            }
        }
        self
    }

    /// The `<function module.name>` display name for the warnings.
    pub fn function(mut self, function: &'static str) -> RoutingOpts {
        self.function = Some(function);
        self
    }

    /// The `type` of the route, after the `'json'` alias resolution the
    /// decorator does; `RouteType::Http` when the decorator did not set one or
    /// set an unknown one (the assert lives in [`route`]).
    pub fn type_of(&self) -> RouteType {
        let raw = self.routing.get("type").and_then(Value::as_str).unwrap_or("http");
        let normalized = if raw == "json" { "jsonrpc" } else { raw };
        RouteType::parse(normalized).unwrap_or(RouteType::Http)
    }
}

/// `route(route=None, **routing)`: build the [`Route`]s of one controller
/// method from its paths and its decorator arguments.
///
/// The Python function returns a decorator wrapping the endpoint in
/// `route_wrapper`; in Rust the `http_route!` macro builds the wrapper and
/// calls this builder, which ports the sanitization of the decorator:
///
/// - `type='json'` is a deprecated alias of `'jsonrpc'` (warning);
/// - the type must be one of the dispatcher types (`_dispatchers` keys:
///   `'http'`, `'jsonrpc'`, `'json2'`), otherwise the decoration panics like
///   the Python assert;
/// - the deprecated `method` parameter is read as `methods` (warning);
/// - `auth='bearer'` defaults `save_session` to `False` and requires
///   `bearer_scope`;
/// - `auth='force_guest'` / `'force_guest_optional'` (the `im_livechat`
///   extension) requires `save_session=False`.
pub fn route(paths: &[&'static str], routing: RoutingOpts, handler: Handler) -> Vec<Route> {
    let fname = routing.function.unwrap_or("<function route>");
    let mut routing = routing;

    // Sanitize the routing.
    if routing.routing.get("type").and_then(Value::as_str) == Some("json") {
        // Python: `warnings.warn(..., DeprecationWarning, stacklevel=3)`
        log::warn!("Since 19.0, @route(type='json') is a deprecated alias to @route(type='jsonrpc')");
        routing.routing.insert("type".into(), Value::from("jsonrpc"));
    }
    let type_str = routing.routing.get("type").and_then(Value::as_str).unwrap_or("http");
    // Python: `assert routing.get('type', 'http') in _dispatchers`
    let type_ = RouteType::parse(type_str).unwrap_or_else(|| {
        panic!("@route(type={type_str:?}) is not one of ['http', 'jsonrpc', 'json2']")
    });
    if !paths.is_empty() {
        routing.routing.insert(
            "routes".into(),
            Value::from(paths.iter().map(|path| path.to_string()).collect::<Vec<_>>()),
        );
    }
    if let Some(wrong) = routing.routing.shift_remove("method") {
        log::warn!("{fname} defined with invalid routing parameter 'method', assuming 'methods'");
        routing.routing.insert("methods".into(), wrong);
    }
    let auth = routing.routing.get("auth").and_then(Value::as_str).map(str::to_string);
    if auth.as_deref() == Some("bearer") {
        // `routing.setdefault('save_session', False)`  # stateless
        routing.routing.entry("save_session".into()).or_insert(Value::from(false));
        if !routing.routing.contains_key("bearer_scope") {
            panic!("bearer_scope must be set for auth='bearer'");
        }
    }
    if auth.as_deref() == Some("force_guest") || auth.as_deref() == Some("force_guest_optional") {
        // im_livechat extension
        let save_session = routing.routing.get("save_session").map_or(true, Value::is_truthy);
        assert!(!save_session, "save_session=False must be set for auth='force_guest'");
    }

    paths
        .iter()
        .map(|path| Route {
            path,
            methods: static_methods(&routing.routing),
            type_,
            auth: auth_of(&routing.routing),
            csrf: bool_opt(&routing.routing, "csrf"),
            readonly: readonly_of(&routing.routing, routing.readonly_fn),
            save_session: bool_opt(&routing.routing, "save_session"),
            cors: routing.cors,
            routing: routing.routing.clone(),
            handler: handler.clone(),
        })
        .collect()
}

/// The `methods` of the routing mapping as the `Route` field (`None` in
/// Python — absent or null — is the empty slice, i.e. all the methods).
fn static_methods(routing: &Object) -> &'static [&'static str] {
    match routing.get("methods") {
        Some(Value::Array(values)) => {
            let methods: Vec<&'static str> = values
                .iter()
                .filter_map(Value::as_str)
                .map(|method| Box::leak(method.to_uppercase().into_boxed_str()) as &'static str)
                .collect();
            Box::leak(methods.into_boxed_slice())
        }
        _ => &[],
    }
}

/// The `auth` of the routing mapping (default `'user'`, like the initial
/// `merged_routing` of `_generate_routing_rules`).
fn auth_of(routing: &Object) -> Auth {
    match routing.get("auth") {
        Some(Value::Str(auth)) => Auth::parse(auth),
        _ => Auth::User,
    }
}

/// A boolean routing value as an `Option` (present and a bool only).
fn bool_opt(routing: &Object, key: &str) -> Option<bool> {
    routing.get(key).and_then(Value::as_bool)
}

/// The `readonly` of the routing mapping: the callable when given, else the
/// boolean of the mapping (absent: `Fixed(false)`, the routing mapping is the
/// source of truth for the merge).
fn readonly_of(routing: &Object, readonly_fn: Option<ReadonlyDyn>) -> Readonly {
    if let Some(readonly_fn) = readonly_fn {
        return Readonly::Dynamic(readonly_fn);
    }
    Readonly::Fixed(routing.get("readonly").is_some_and(Value::is_truthy))
}

// ---------------------------------------------------------------------------
// The merging of the @route arguments along an override chain
// ---------------------------------------------------------------------------

/// The merged routing of one controller method, accumulated along its
/// override chain (`merged_routing` of `_generate_routing_rules`). The
/// mapping mirrors the Python dict: a key is present only when a method of
/// the chain defined it (that is what `dict.update` of the decorator
/// arguments does), and `readonly` may come from a callable.
#[derive(Clone, Debug, Default)]
pub(crate) struct MergedRouting {
    /// The accumulated routing values.
    dict: Object,
    /// A callable `readonly` seen in the chain.
    readonly_fn: Option<ReadonlyDyn>,
}

impl MergedRouting {
    /// The initial value of the loop (`merged_routing` starts as
    /// `{'auth': 'user', 'methods': None, 'routes': []}`).
    fn initial() -> MergedRouting {
        let mut dict = Object::new();
        dict.insert("auth".into(), Value::from("user"));
        dict.insert("methods".into(), null);
        dict.insert("routes".into(), Value::Array(Vec::new()));
        MergedRouting { dict, readonly_fn: None }
    }

    /// The routing of one `@route`-decorated method (its
    /// `original_routing`): the sanitized mapping the decorator built.
    ///
    /// The routes built by [`route`] keep the routing keys in
    /// `Route.routing`; routes built by hand project their typed fields into
    /// the mapping (their values then count as explicit, see the status
    /// file).
    fn from_route(route: &Route) -> MergedRouting {
        let mut dict = route.routing.clone();
        // The routes built by [`route`] carry the standard keys in the mapping
        // only when the decorator defined them (the presence of a key is the
        // merge semantics); routes built by hand have an empty mapping, and
        // their typed fields are projected into it (the values then count as
        // explicit, see the status file).
        let hand_built = route.routing.is_empty();
        dict.entry("routes".into()).or_insert_with(|| Value::from(vec![route.path.to_string()]));
        if hand_built {
            dict.entry("type".into()).or_insert_with(|| Value::from(route.type_.routing_type()));
            dict.entry("auth".into()).or_insert_with(|| Value::from(route.auth.as_str()));
            if !route.methods.is_empty() {
                dict.entry("methods".into()).or_insert_with(|| {
                    Value::from(route.methods.iter().map(|method| method.to_string()).collect::<Vec<_>>())
                });
            }
            if let Some(csrf) = route.csrf {
                dict.entry("csrf".into()).or_insert(Value::from(csrf));
            }
            if let Some(save_session) = route.save_session {
                dict.entry("save_session".into()).or_insert(Value::from(save_session));
            }
            if let Some(cors) = route.cors {
                dict.entry("cors".into()).or_insert(Value::from(cors));
            }
            if let Readonly::Fixed(readonly) = route.readonly {
                dict.entry("readonly".into()).or_insert(Value::from(readonly));
            }
        }
        let readonly_fn = match route.readonly {
            Readonly::Dynamic(readonly_fn) => Some(readonly_fn),
            Readonly::Fixed(_) => None,
        };
        MergedRouting { dict, readonly_fn }
    }

    /// `merged_routing.update(submethod.original_routing)`: the values the
    /// override defines override the accumulated ones; the keys it does not
    /// define are kept (the presence of a key is the Python dict semantics).
    fn update_from(&mut self, submethod: MergedRouting) {
        let defines_readonly =
            submethod.dict.contains_key("readonly") || submethod.readonly_fn.is_some();
        for (key, value) in submethod.dict {
            self.dict.insert(key, value);
        }
        if defines_readonly {
            self.readonly_fn = submethod.readonly_fn;
        }
    }

    /// The type of the merged routing (the `'type'` value; the first method
    /// of the chain defined it, directly or by default).
    fn type_(&self) -> RouteType {
        self.dict
            .get("type")
            .and_then(Value::as_str)
            .and_then(RouteType::parse)
            .unwrap_or(RouteType::Http)
    }

    /// The auth of the merged routing.
    fn auth(&self) -> Auth {
        match self.dict.get("auth").and_then(Value::as_str) {
            Some(auth) => Auth::parse(auth),
            None => Auth::User,
        }
    }
}

/// Verify and complete the route definition
/// (`_check_and_complete_route_definition`).
///
/// * Ensure 'type' is defined on each method's own routing.
/// * Ensure overrides don't change the routing type or the read/write mode.
///
/// - `controller`: the endpoint display name of the warnings (Python logs
///   `'{cls.__module__}.{cls.__name__}.{method_name}'`; the port logs the
///   route path, the handler having no name);
/// - `submethod`: the routing of the override, mutated like the Python
///   mutates `submethod.original_routing`;
/// - `merged_routing`: accumulated routing values.
pub(crate) fn check_and_complete_route_definition(
    controller: &str,
    submethod: &mut MergedRouting,
    merged_routing: &mut MergedRouting,
) {
    // Ensure 'type' is defined on each method's own routing.
    let default_type = submethod
        .dict
        .get("type")
        .and_then(Value::as_str)
        .and_then(RouteType::parse)
        .unwrap_or(RouteType::Http);
    let routing_type = merged_routing
        .dict
        .entry("type".into())
        .or_insert_with(|| Value::from(default_type.routing_type()))
        .clone();
    let routing_type =
        RouteType::parse(routing_type.as_str().unwrap_or("http")).unwrap_or(RouteType::Http);
    let child_type = submethod.dict.get("type").and_then(Value::as_str).and_then(RouteType::parse);
    if let Some(child_type) = child_type {
        if child_type != routing_type {
            log::warn!(
                "The endpoint {controller} changes the route type, using the original type: {:?}.",
                routing_type.routing_type()
            );
        }
    }
    submethod.dict.insert("type".into(), Value::from(routing_type.routing_type()));

    // Ensure overrides don't change the read/write mode.
    let default_auth = submethod
        .dict
        .get("auth")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| merged_routing.dict.get("auth").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| "user".to_string());
    let default_mode = submethod
        .dict
        .get("readonly")
        .map(Value::is_truthy)
        .unwrap_or(default_auth == "none");
    let parent_readonly = merged_routing
        .dict
        .entry("readonly".into())
        .or_insert(Value::from(default_mode))
        .is_truthy();
    let child_readonly = submethod.dict.get("readonly").map(Value::is_truthy);
    if let Some(child_readonly) = child_readonly {
        // Python: `child_readonly not in (None, parent_readonly) and not
        // callable(child_readonly)` — a callable readonly skips the check.
        if child_readonly != parent_readonly && submethod.readonly_fn.is_none() {
            log::warn!(
                "The endpoint {controller} made the route {} altough its parent was defined as {}. \
                 Setting the route read/write.",
                if child_readonly { "readonly" } else { "read/write" },
                if parent_readonly { "readonly" } else { "read/write" },
            );
            submethod.dict.insert("readonly".into(), Value::from(false));
        }
    }
}

/// Two-fold algorithm used to (1) determine which method in the controller
/// inheritance tree should bind to what URL with respect to the list of
/// installed modules and (2) merge the various @route arguments of said
/// method with the @route arguments of the method it overrides
/// (`_generate_routing_rules`).
///
/// - `modules`: the module names whose controllers serve (`''` for the
///   controllers defined outside of the addons, `nodb` maps pass
///   `[''] + server_wide_modules`);
/// - `nodb_only`: keep only the `auth='none'` routes (the database-free
///   routing map);
/// - `converters`: kept for the Python signature (ir.http passes
///   `_get_converters()`); the Python body never used it either, the rule
///   table takes the converters at `RoutingMap::add` time.
///
/// The `build_controllers`/`get_leaf_classes` dance of the Python collapses
/// here: the controllers are data, so the candidates are the registered
/// routes of `modules` in module order, and the override chain of a method is
/// the group of routes sharing its path (a later addon's route with the same
/// path extends the earlier one, docs/HTTP_DESIGN.md §3).
pub fn generate_routing_rules(
    modules: &[String],
    nodb_only: bool,
    _converters: Option<&IndexMap<String, converters::Converter>>,
) -> Vec<(String, Route)> {
    let children_classes = Controller::children_classes();

    // build_controllers(): the controllers defined outside of odoo addons are
    // outside of the controller inheritance/extension mechanism; the addons'
    // controllers follow the `modules` order.
    let mut candidates: Vec<Route> = Vec::new();
    if let Some(routes) = children_classes.get("") {
        candidates.extend(routes.iter().cloned());
    }
    for module in modules {
        if let Some(routes) = children_classes.get(module) {
            candidates.extend(routes.iter().cloned());
        }
    }

    // The override chains: one group per route path, merged ancestors first
    // (the modules come in dependency order, so the last definition of a path
    // is the most-derived implementation and its handler serves).
    let mut merged: IndexMap<&'static str, (MergedRouting, Route)> = IndexMap::new();
    for candidate in candidates {
        match merged.entry(candidate.path) {
            indexmap::map::Entry::Vacant(entry) => {
                let mut accumulated = MergedRouting::initial();
                let mut submethod = MergedRouting::from_route(&candidate);
                check_and_complete_route_definition(candidate.path, &mut submethod, &mut accumulated);
                accumulated.update_from(submethod);
                entry.insert((accumulated, candidate));
            }
            indexmap::map::Entry::Occupied(mut entry) => {
                let (accumulated, holder) = entry.get_mut();
                let mut submethod = MergedRouting::from_route(&candidate);
                check_and_complete_route_definition(candidate.path, &mut submethod, accumulated);
                accumulated.update_from(submethod);
                // the endpoint keeps the most-derived implementation (`method`
                // is the merged class's method in Python)
                *holder = candidate;
            }
        }
    }

    let mut rules = Vec::new();
    for (path, (merged_routing, mut endpoint)) in merged {
        // `if not merged_routing['routes']: warning; continue`
        let routes: Vec<String> = merged_routing
            .dict
            .get("routes")
            .and_then(Value::as_slice)
            .map(|routes| routes.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        if routes.is_empty() {
            log::warn!("{path} is a controller endpoint without any route, skipping.");
            continue;
        }

        // `if nodb_only and merged_routing['auth'] != "none": continue`
        if nodb_only && merged_routing.auth() != Auth::None {
            continue;
        }

        for url in routes {
            // the endpoint duplicates the method with the merged routing
            // assigned ONLY on the duplicated function, to keep the method's
            // immutability
            apply_merged_routing(&mut endpoint, &merged_routing);
            rules.push((url, endpoint.clone()));
        }
    }
    rules
}

/// Write the merged routing into the endpoint (`endpoint.routing =
/// merged_routing` on the duplicated function): the typed fields of the
/// [`Route`] and the routing mapping.
fn apply_merged_routing(endpoint: &mut Route, merged: &MergedRouting) {
    endpoint.type_ = merged.type_();
    endpoint.auth = merged.auth();
    endpoint.methods = static_methods(&merged.dict);
    endpoint.csrf = bool_opt(&merged.dict, "csrf");
    endpoint.save_session = bool_opt(&merged.dict, "save_session");
    endpoint.cors = merged.dict.get("cors").and_then(Value::as_str).map(static_str);
    endpoint.readonly = readonly_of(&merged.dict, merged.readonly_fn);
    endpoint.routing = merged.dict.clone();
}

/// A `'static` copy of a string owned by a routing mapping (the merged routes
/// are built once per routing map; see the status file).
fn static_str(value: &str) -> &'static str {
    Box::leak(value.to_string().into_boxed_str())
}

#[cfg(test)]
#[path = "routing_map/tests.rs"]
mod tests;
