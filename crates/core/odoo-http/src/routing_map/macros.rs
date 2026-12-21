//! The `http_route!` macro — the port of the `route` decorator usage
//! (submodule of `routing_map.rs`).
//!
//! Python decorates a controller method with `@route('/path', **routing)` and
//! wraps it in `route_wrapper`; the port wraps the body of an
//! `async fn(req: &Request, args: RouteArgs) -> OdooResult<Response>` in a
//! [`Handler`](crate::routing_map::Handler) closure (docs/HTTP_DESIGN.md §3,
//! the HTTP counterpart of the ORM's `method!`).
//!
//! ```ignore
//! http_route! {
//!     /// List the databases.  (the docstring)
//!     @route(
//!         "/web/database/list",
//!         methods = ["POST"],
//!         type = "jsonrpc",
//!         auth = "none",
//!         csrf = false,
//!     )
//!     async fn list_databases(req: &Request, args: RouteArgs) -> OdooResult<Response> {
//!         let databases = router::db_list(false, None).await.unwrap_or_default();
//!         Ok(req.make_json_response(&v!({"databases": databases}), HeaderMap::new(), None, 200).await?)
//!     }
//! }
//!
//! pub fn routes() -> Vec<Route> {
//!     list_databases()   // the macro expands to a function returning the routes
//! }
//! ```
//!
//! The options of the `@route(...)` clause are the parameters of the Python
//! decorator (`type`, `auth`, `methods`, `cors`, `csrf`, `readonly`,
//! `save_session`, `method` for the deprecated alias, and any of the remaining
//! `**routing`, e.g. `bearer_scope = "..."`); [`route`](crate::routing_map::route)
//! sanitizes them exactly like the decorator does. The optional
//! `kwargs = (a, b)` clause stands for the parameters the method actually uses
//! (Python's `filter_kwargs` introspects the signature; the port declares
//! them): the other query/form parameters are dropped with the route_wrapper
//! warning, and a method reading `args.kwargs` itself simply omits the clause.
//! The `kwargs` clause comes right after the paths.

/// Wrap an endpoint body into a [`Handler`](crate::routing_map::Handler) and
/// expose a function named after the endpoint returning its
/// [`Route`](crate::routing_map::Route)s, with the sanitization of the Python
/// `route` decorator.
#[macro_export]
macro_rules! http_route {
    // -- with a `kwargs = (...)` clause (the parameters the method uses) ----
    (
        $(#[doc = $doc:expr])*
        @route($($path:literal),+ $(,)? kwargs = ($($kwarg:ident),* $(,)?) $(,)? $($key:ident = $value:expr),* $(,)?)
        async fn $name:ident($req:ident : &Request, $args:ident : RouteArgs) -> OdooResult<Response> $body:block
    ) => {
        $crate::http_route!(@build
            $(#[doc = $doc])*
            $name($req, $args) $body
            routes: [$($path),+]
            kwargs: [$($kwarg),*]
            options: [$($key = $value),*]
        );
    };

    // -- without the kwargs clause (the method reads `args.kwargs` itself) --
    (
        $(#[doc = $doc:expr])*
        @route($($path:literal),+ $(,)? $($key:ident = $value:expr),* $(,)?)
        async fn $name:ident($req:ident : &Request, $args:ident : RouteArgs) -> OdooResult<Response> $body:block
    ) => {
        $crate::http_route!(@build
            $(#[doc = $doc])*
            $name($req, $args) $body
            routes: [$($path),+]
            kwargs: []
            options: [$($key = $value),*]
        );
    };

    // -- the expansion: the endpoint Handler with the route_wrapper body and
    //    a function named after the endpoint returning its routes ------------
    (
        @build
        $(#[doc = $doc:expr])*
        $name:ident($req:ident, $args:ident) $body:block
        routes: [$($path:literal),+]
        kwargs: [$($kwarg:ident),*]
        options: [$($key:ident = $value:expr),*]
    ) => {
        $(#[doc = $doc])*
        pub fn $name() -> ::std::vec::Vec<$crate::routing_map::Route> {
            // The `fname` of the Python decorator (`<function module.name>`),
            // used by the warnings of `route()` and `route_wrapper`; leaked so
            // that the handler stays `'static`.
            let fname: &'static ::std::primitive::str = ::std::boxed::Box::leak(
                ::std::format!("<function {}.{}>", ::std::module_path!(), ::std::stringify!($name))
                    .into_boxed_str(),
            );
            // The parameters the method uses (`filter_kwargs`).
            let accepted: &'static [&'static ::std::primitive::str] = ::std::boxed::Box::leak(
                ::std::vec![$(::std::stringify!($kwarg)),*].into_boxed_slice(),
            );
            // The routing options of the clause; the resolved type decides
            // whether `route_wrapper` runs the result through `Response.load`.
            let routing = $crate::routing_map::RoutingOpts::new()
                $(.set_option(::std::stringify!($key), $value))*;
            let type_ = $crate::routing_map::RoutingOpts::type_of(&routing);

            // The endpoint of the route (the `route_wrapper` of the Python
            // decorator). A plain `Arc`, built per call of the function (a
            // `static` initializer cannot capture the values above).
            let handler: $crate::routing_map::Handler = ::std::sync::Arc::new(
                move |$req: &'_ $crate::requestlib::Request,
                      mut $args: $crate::routing_map::RouteArgs|
                      -> $crate::routing_map::BoxedHandler<'_> {
                    // `filter_kwargs(endpoint, params)`: only the
                    // declared parameters reach the method, the others
                    // are dropped with the route_wrapper warning (an
                    // empty clause keeps everything, like a `**kw`).
                    if !accepted.is_empty() {
                        let mut params_ok = ::odoo::Object::new();
                        let mut params_ko = ::std::vec::Vec::new();
                        for (key, value) in ::std::mem::take(&mut $args.kwargs) {
                            if accepted.contains(&key.as_str()) {
                                params_ok.insert(key, value);
                            } else {
                                params_ko.push(key);
                            }
                        }
                        if !params_ko.is_empty() {
                            ::log::warn!("{fname} called ignoring args {:?}", params_ko);
                        }
                        $args.kwargs = params_ok;
                    }
                    ::std::boxed::Box::pin(async move {
                        let result: ::odoo::OdooResult<$crate::response::Response> = async {
                            $body
                        }
                        .await;
                        // `routing['type'] == 'http'`: the result goes
                        // through `Response.load` (route_wrapper).
                        if type_ == $crate::routing_map::RouteType::Http {
                            $crate::response::Response::load(
                                $crate::response::EndpointResult::Response(result?),
                                fname,
                            )
                        } else {
                            result
                        }
                    })
                },
            );
            // The `route()` decorator: sanitize the routing and build one
            // Route per path.
            $crate::routing_map::route(&[$($path),+], routing, handler)
        }
    };
}
