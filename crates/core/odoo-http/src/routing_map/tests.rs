//! Tests of `routing_map.rs`: the `route` decorator sanitization, the
//! `http_route!` macro, the override-chain merging
//! (`_check_and_complete_route_definition`) and `_generate_routing_rules`.

use super::*;
use crate::requestlib::HttpRequest;

use bytes::Bytes;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;

/// A dummy request for the handler calls of the tests.
fn dummy_request(path: &str) -> Request {
    let http = http::Request::builder()
        .method(http::Method::GET)
        .uri(path)
        .body(Bytes::new())
        .unwrap();
    Request::new(HttpRequest::new(http, None))
}

// ---------------------------------------------------------------------------
// route(): the sanitization of the decorator
// ---------------------------------------------------------------------------

fn handler() -> Handler {
    Arc::new(|_req: &Request, _args: RouteArgs| -> BoxedHandler<'_> {
        Box::pin(async { Ok(Response::new("ok")) })
    })
}

/// One `Route` for the tests (`route()` builds one per path).
fn route_one(path: &'static str, routing: RoutingOpts) -> Route {
    route(&[path], routing, handler()).remove(0)
}

/// The routing dict a `route()` call produces for one path.
fn route_dict(path: &'static str, routing: RoutingOpts) -> Object {
    let routes = route(&[path], routing, handler());
    assert_eq!(routes.len(), 1);
    routes[0].routing_dict()
}

/// `route('/x')`: the defaults of the decorator (`type='http'`, `auth` left to
/// the merge, all methods).
#[test]
fn test_route_defaults() {
    let dict = route_dict("/x", RoutingOpts::new());
    assert_eq!(dict.get("routes"), Some(&Value::from(vec!["/x"])));
    assert_eq!(dict.get("type"), Some(&Value::from("http")));
    // methods None: the Route keeps the empty slice and routing_dict() an
    // empty list
    assert_eq!(dict.get("methods"), Some(&Value::from(Vec::<String>::new())));

    let routes = route(&["/x"], RoutingOpts::new(), handler());
    assert_eq!(routes[0].type_, RouteType::Http);
    assert_eq!(routes[0].methods, &[] as &[&str]);
    assert_eq!(routes[0].auth, Auth::User); // auth_of: the default of the merge
}

/// `type='json'` is a deprecated alias of `'jsonrpc'`.
#[test]
fn test_route_type_json_alias() {
    let opts = RoutingOpts::new().set_option("type", "json");
    let dict = route_dict("/x", opts);
    assert_eq!(dict.get("type"), Some(&Value::from("jsonrpc")));
}

/// An unknown type hits the Python assert.
#[test]
#[should_panic(expected = "@route(type=")]
fn test_route_unknown_type_panics() {
    let opts = RoutingOpts::new().set_option("type", "soap");
    let _ = route(&["/x"], opts, handler());
}

/// The deprecated `method` parameter is read as `methods`, with the warning.
#[test]
fn test_route_method_alias() {
    let dict = route_dict("/x", RoutingOpts::new().set_option("method", ["POST"]));
    assert_eq!(dict.get("methods"), Some(&Value::from(vec!["POST"])));
    assert!(dict.get("method").is_none());
    // the Route field is uppercased like the rule table expects
    let routes = route(&["/x"], RoutingOpts::new().set_option("method", ["POST"]), handler());
    assert_eq!(routes[0].methods, &["POST"]);
}

/// `auth='bearer'` defaults `save_session` to False and requires
/// `bearer_scope`.
#[test]
fn test_route_bearer() {
    let opts = RoutingOpts::new().set_option("auth", "bearer");
    // Python: `assert 'bearer_scope' in routing`
    let result = std::panic::catch_unwind(AssertUnwindSafe(move || route_dict("/x", opts)));
    assert!(result.is_err());

    let opts = RoutingOpts::new()
        .set_option("auth", "bearer")
        .set_option("bearer_scope", "readonly");
    let dict = route_dict("/x", opts.clone());
    assert_eq!(dict.get("save_session"), Some(&Value::from(false)));
    assert_eq!(dict.get("bearer_scope"), Some(&Value::from("readonly")));
    let routes = route(&["/x"], opts, handler());
    assert_eq!(routes[0].save_session, Some(false));
    // an explicit save_session wins over the default
    let opts = RoutingOpts::new()
        .set_option("auth", "bearer")
        .set_option("bearer_scope", "readonly")
        .set_option("save_session", true);
    let dict = route_dict("/x", opts);
    assert_eq!(dict.get("save_session"), Some(&Value::from(true)));
}

/// `auth='force_guest'` (the im_livechat extension) requires save_session=False.
#[test]
fn test_route_force_guest() {
    let opts = RoutingOpts::new().set_option("auth", "force_guest");
    let result = std::panic::catch_unwind(AssertUnwindSafe(move || route_dict("/x", opts)));
    assert!(result.is_err());

    let opts = RoutingOpts::new()
        .set_option("auth", "force_guest")
        .set_option("save_session", false);
    let dict = route_dict("/x", opts);
    assert_eq!(dict.get("auth"), Some(&Value::from("force_guest")));
}

/// Several paths build one Route per path, sharing the handler.
#[test]
fn test_route_several_paths() {
    let routes = route(&["/a", "/b"], RoutingOpts::new(), handler());
    assert_eq!(routes.len(), 2);
    assert_eq!(routes[0].path, "/a");
    assert_eq!(routes[1].path, "/b");
    assert!(Arc::ptr_eq(&routes[0].handler, &routes[1].handler));
}

/// A callable `readonly` is kept on the Route.
#[test]
fn test_route_readonly_callable() {
    fn readonly(_route: &Route, _args: &RouteArgs) -> bool {
        true
    }
    let opts = RoutingOpts::new().set_option("readonly", readonly as ReadonlyDyn);
    let routes = route(&["/x"], opts, handler());
    assert!(matches!(routes[0].readonly, Readonly::Dynamic(_)));
    // a boolean readonly is in the routing mapping
    let opts = RoutingOpts::new().set_option("readonly", true);
    let routes = route(&["/x"], opts, handler());
    assert_eq!(routes[0].routing.get("readonly"), Some(&Value::from(true)));
    assert!(matches!(routes[0].readonly, Readonly::Fixed(true)));
}

// ---------------------------------------------------------------------------
// http_route!: the route_wrapper semantics
// ---------------------------------------------------------------------------

/// The macro-generated handler is held by a `Route` and callable; the kwargs
/// clause filters the parameters the method uses and `type='http'` runs the
/// result through `Response.load`.
#[tokio::test]
async fn test_http_route_macro() {
    crate::http_route! {
        /// A test endpoint.
        @route(
            "/macro/<int:n>",
            kwargs = (keep),
            methods = ["GET"],
        )
        async fn macro_endpoint(req: &Request, args: RouteArgs) -> OdooResult<Response> {
            let keep = args.kwargs.get("keep").map(|value| value.to_string()).unwrap_or_default();
            let dropped = args.kwargs.get("dropped").map(|value| value.to_string()).unwrap_or_default();
            let n = args.path.get("n").map(|value| value.to_string()).unwrap_or_default();
            Ok(req.make_response(format!("n={n} keep={keep} dropped={dropped}"), http::HeaderMap::new(), None, 200).await?)
        }
    }

    let routes = macro_endpoint();
    assert_eq!(routes.len(), 1);
    let route = &routes[0];
    assert_eq!(route.path, "/macro/<int:n>");
    assert_eq!(route.methods, &["GET"]);
    assert_eq!(route.type_, RouteType::Http);

    // call the handler the Route holds, with an extra kwarg the method does
    // not use: it is dropped (route_wrapper logs it)
    let request = dummy_request("/macro/3");
    let mut args = RouteArgs::default();
    args.path.insert("n".into(), Value::from(3));
    args.kwargs.insert("keep".into(), Value::from("yes"));
    args.kwargs.insert("dropped".into(), Value::from("no"));
    let response = (route.handler)(&request, args).await.unwrap();
    let body = response.data().unwrap().as_ref().to_vec();
    let body = String::from_utf8(body).unwrap();
    assert_eq!(body, "n=3 keep=yes dropped=");

    // the result of a type='http' endpoint went through Response.load: the
    // default content type is set, like `Response.load` of a Response does
    assert_eq!(
        response.headers().get(http::header::CONTENT_TYPE).unwrap().to_str().unwrap(),
        "text/html; charset=utf-8"
    );
}

/// A `type = "json"` endpoint is a JsonRpc one (the deprecated alias), and its
/// result does not go through `Response.load`.
#[tokio::test]
async fn test_http_route_macro_json() {
    crate::http_route! {
        /// A test jsonrpc endpoint.
        @route("/macro/json", type = "json")
        async fn macro_json_endpoint(_req: &Request, _args: RouteArgs) -> OdooResult<Response> {
            Ok(Response::new("raw"))
        }
    }

    let routes = macro_json_endpoint();
    assert_eq!(routes[0].type_, RouteType::JsonRpc);

    let request = dummy_request("/macro/json");
    let response = (routes[0].handler)(&request, RouteArgs::default()).await.unwrap();
    // a Response return value passes through even for jsonrpc routes
    assert_eq!(response.data().unwrap().as_ref(), b"raw");
}

/// Without the `kwargs` clause everything passes through (a `**kw` method).
#[tokio::test]
async fn test_http_route_macro_all_kwargs() {
    crate::http_route! {
        /// A test endpoint taking everything.
        @route("/macro/kw")
        async fn macro_kw_endpoint(req: &Request, args: RouteArgs) -> OdooResult<Response> {
            let keys: Vec<String> = args.kwargs.keys().cloned().collect();
            Ok(req.make_response(keys.join(","), http::HeaderMap::new(), None, 200).await?)
        }
    }

    let routes = macro_kw_endpoint();
    let request = dummy_request("/macro/kw");
    let mut args = RouteArgs::default();
    args.kwargs.insert("a".into(), Value::from(1));
    args.kwargs.insert("b".into(), Value::from(2));
    let response = (routes[0].handler)(&request, args).await.unwrap();
    assert_eq!(response.data().unwrap().as_ref(), b"a,b");
}

/// The macro builds its routes through `route()`: the sanitization applies
/// (`auth='bearer'` without `bearer_scope` panics like the Python assert).
#[test]
#[should_panic(expected = "bearer_scope must be set")]
fn test_http_route_macro_sanitized() {
    crate::http_route! {
        /// A test bearer endpoint.
        @route("/macro/bearer", auth = "bearer")
        async fn macro_bearer_endpoint(_req: &Request, _args: RouteArgs) -> OdooResult<Response> {
            unreachable!()
        }
    }
    // building the routes runs the sanitization of the decorator
    let _ = macro_bearer_endpoint();
}

// ---------------------------------------------------------------------------
// _check_and_complete_route_definition: the merging rules
// ---------------------------------------------------------------------------

fn merged_pair(child: Route) -> (MergedRouting, MergedRouting) {
    let mut accumulated = MergedRouting::initial();
    let mut submethod = MergedRouting::from_route(&child);
    check_and_complete_route_definition(child.path, &mut submethod, &mut accumulated);
    accumulated.update_from(submethod);
    (accumulated, MergedRouting::initial())
}

/// The type of the first (most root) method wins; an override that changes it
/// keeps the original type.
#[test]
fn test_merge_type_pinned() {
    let parent = route_one("/x", RoutingOpts::new().set_option("type", "jsonrpc"));
    let mut accumulated = MergedRouting::initial();
    let mut submethod = MergedRouting::from_route(&parent);
    check_and_complete_route_definition("/x", &mut submethod, &mut accumulated);
    assert_eq!(accumulated.type_(), RouteType::JsonRpc);

    // an override without a type does not change it
    let child = route_one("/x", RoutingOpts::new());
    let mut submethod = MergedRouting::from_route(&child);
    check_and_complete_route_definition("/x", &mut submethod, &mut accumulated);
    assert_eq!(accumulated.type_(), RouteType::JsonRpc);

    // an override with a different type is warned and pinned back
    let child = route_one("/x", RoutingOpts::new().set_option("type", "http"));
    let mut submethod = MergedRouting::from_route(&child);
    check_and_complete_route_definition("/x", &mut submethod, &mut accumulated);
    assert_eq!(accumulated.type_(), RouteType::JsonRpc);
}

/// The readonly mode: an override that flips it is reset to read/write with a
/// warning; a callable readonly skips the check.
#[test]
fn test_merge_readonly() {
    // parent readonly (auth='none' defaults the mode to readonly)
    let parent = route_one("/x", RoutingOpts::new().set_option("auth", "none"));
    let mut accumulated = MergedRouting::initial();
    let mut submethod = MergedRouting::from_route(&parent);
    check_and_complete_route_definition("/x", &mut submethod, &mut accumulated);
    assert_eq!(accumulated.dict.get("readonly"), Some(&Value::from(true)));

    // a child that does not define readonly keeps the parent's mode
    let child = route_one("/x", RoutingOpts::new());
    let mut submethod = MergedRouting::from_route(&child);
    check_and_complete_route_definition("/x", &mut submethod, &mut accumulated);
    assert!(submethod.dict.get("readonly").is_none());
    assert_eq!(accumulated.dict.get("readonly"), Some(&Value::from(true)));

    // a child that flips to read/write explicitly is forced back to False
    let child = route_one("/x", RoutingOpts::new().set_option("readonly", false));
    let mut submethod = MergedRouting::from_route(&child);
    check_and_complete_route_definition("/x", &mut submethod, &mut accumulated);
    assert_eq!(submethod.dict.get("readonly"), Some(&Value::from(false)));

    // a callable readonly skips the check and lands in the merged routing
    fn readonly(_route: &Route, _args: &RouteArgs) -> bool {
        true
    }
    let child = route_one("/x", RoutingOpts::new().set_option("readonly", readonly as ReadonlyDyn));
    let mut accumulated2 = MergedRouting::initial();
    let mut submethod = MergedRouting::from_route(&child);
    assert!(matches!(submethod.readonly_fn, Some(_)));
    check_and_complete_route_definition("/x", &mut submethod, &mut accumulated2);
    accumulated2.update_from(submethod);
    assert!(accumulated2.readonly_fn.is_some());
}

/// The values the override does not define are inherited (the Python
/// `dict.update` presence semantics).
#[test]
fn test_merge_inherits_undefined_keys() {
    let parent = route_one("/x", RoutingOpts::new().set_option("csrf", true).set_option("cors", "*"));
    let (accumulated, _) = merged_pair(parent.clone());
    assert_eq!(accumulated.dict.get("csrf"), Some(&Value::from(true)));
    assert_eq!(accumulated.dict.get("cors"), Some(&Value::from("*")));
    assert_eq!(accumulated.dict.get("auth"), Some(&Value::from("user"))); // the initial value

    // a child without those keys keeps them
    let child = route_one("/x", RoutingOpts::new().set_option("auth", "public"));
    let mut accumulated = MergedRouting::initial();
    let mut submethod = MergedRouting::from_route(&parent);
    check_and_complete_route_definition("/x", &mut submethod, &mut accumulated);
    accumulated.update_from(submethod);
    let mut submethod = MergedRouting::from_route(&child);
    check_and_complete_route_definition("/x", &mut submethod, &mut accumulated);
    accumulated.update_from(submethod);
    assert_eq!(accumulated.dict.get("auth"), Some(&Value::from("public")));
    assert_eq!(accumulated.dict.get("csrf"), Some(&Value::from(true)));
}

// ---------------------------------------------------------------------------
// _generate_routing_rules
// ---------------------------------------------------------------------------

/// `_generate_routing_rules`: the routes of the given modules, the override
/// chain merged, `nodb_only` filtering to `auth='none'`.
#[test]
fn test_generate_routing_rules() {
    // a base route and its override from another module
    Controller::register(
        "routing_base",
        route(
            &["/gen/<int:id>"],
            RoutingOpts::new().set_option("type", "http").set_option("auth", "public"),
            handler(),
        ),
    );
    Controller::register(
        "routing_ext",
        route(
            &["/gen/<int:id>"],
            RoutingOpts::new().set_option("csrf", false),
            handler(),
        ),
    );
    // an auth='none' route for the nodb map
    Controller::register(
        "routing_base",
        route(
            &["/gen_nodb"],
            RoutingOpts::new().set_option("auth", "none"),
            handler(),
        ),
    );

    let modules = vec!["routing_base".to_string(), "routing_ext".to_string()];
    let rules = generate_routing_rules(&modules, false, None);
    let merged = rules.iter().find(|(url, _)| url == "/gen/<int:id>").expect("merged route");
    // the merge inherited auth from the base and csrf from the extension
    assert_eq!(merged.1.auth, Auth::Public);
    assert_eq!(merged.1.csrf, Some(false));
    assert_eq!(merged.1.type_, RouteType::Http);
    // the routing mapping carries the standard keys, like the Python
    // `endpoint.routing`
    assert_eq!(merged.1.routing.get("auth"), Some(&Value::from("public")));
    assert_eq!(merged.1.routing.get("csrf"), Some(&Value::from(false)));
    assert_eq!(merged.1.routing.get("routes"), Some(&Value::from(vec!["/gen/<int:id>"])));

    // nodb_only keeps only auth='none'
    let nodb_rules = generate_routing_rules(&modules, true, None);
    assert!(nodb_rules.iter().all(|(_, route)| route.auth == Auth::None));
    assert!(nodb_rules.iter().any(|(url, _)| url == "/gen_nodb"));
    assert!(!nodb_rules.iter().any(|(url, _)| url == "/gen/<int:id>"));

    // a module not in the list does not contribute its routes (the `''`
    // module may contribute its own)
    let rules = generate_routing_rules(&["routing_other".to_string()], false, None);
    assert!(!rules.iter().any(|(url, _)| url == "/gen/<int:id>"));
    assert!(!rules.iter().any(|(url, _)| url == "/gen_nodb"));
}

/// Routes defined outside of the addons (`''`) always take part, like the
/// Python `build_controllers`.
#[test]
fn test_generate_routing_rules_nodb_module() {
    Controller::register(
        "",
        route(&["/gen_free"], RoutingOpts::new().set_option("auth", "none"), handler()),
    );
    let rules = generate_routing_rules(&[], false, None);
    assert!(rules.iter().any(|(url, _)| url == "/gen_free"));
}

/// The routes built by the merge land in a routing map and match.
#[test]
fn test_generated_routes_match() {
    let modules = vec!["routing_match".to_string()];
    Controller::register(
        "routing_match",
        route(
            &["/gen_match/<int:id>"],
            RoutingOpts::new().set_option("auth", "none").set_option("methods", ["GET"]),
            handler(),
        ),
    );
    let rules = generate_routing_rules(&modules, false, None);
    let mut map = rules::RoutingMap::new(false);
    let converters = converters::default_converters();
    for (url, endpoint) in rules {
        map.add(&url, endpoint, &converters).unwrap();
    }
    let (endpoint, args) = map.match_route("GET", "/gen_match/7", None).unwrap();
    assert_eq!(endpoint.auth, Auth::None);
    assert_eq!(args.path.get("id"), Some(&Value::from(7)));
    assert!(matches!(map.match_route("DELETE", "/gen_match/7", None), Err(rules::MatchError::MethodNotAllowed(_))));
}

// ---------------------------------------------------------------------------
// Controller
// ---------------------------------------------------------------------------

/// `Controller.env` is None outside a request; inside one it is the request
/// environment.
#[tokio::test]
async fn test_controller_env() {
    assert!(Controller::env().is_none());
    // a request without a database has no environment either
    let request = dummy_request("/");
    let _ = crate::root::with_request(request, async {
        assert!(Controller::env().is_none());
    })
    .await;
}

/// `submap(routing, ROUTING_KEYS)`: only the routing keys are kept.
#[test]
fn test_submap_routing_keys() {
    let mut routing = Object::new();
    routing.insert("methods".into(), Value::from(vec!["GET"]));
    routing.insert("host".into(), Value::from("odoo.com"));
    routing.insert("website".into(), Value::from(true)); // not a routing key
    let sub = submap_routing_keys(&routing);
    assert!(sub.contains_key("methods"));
    assert!(sub.contains_key("host"));
    assert!(!sub.contains_key("website"));
}
