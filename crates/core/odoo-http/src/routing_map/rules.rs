//! The routing map: the port of the parts of `werkzeug.routing` that
//! `routing_map.rs` and `router.rs` rely on (`Map`, `Rule`, the match errors),
//! submodule of `routing_map.rs`.
//!
//! Odoo builds every routing map with `werkzeug.routing.Map(strict_slashes=False)`
//! and rules with `merge_slashes=False` (router.py:219, ir_http.py:526-532);
//! the rules carry the `ROUTING_KEYS` of the merged routing (`methods`,
//! `host`, `redirect_to`, `strict_slashes`, `defaults`, `websocket`,
//! `build_only`). Matching a path binds the converters (`<int:id>`,
//! `<path:rest>`, ...) and returns the endpoint with its arguments, exactly
//! like `Map.bind_to_environ(environ).match(path_info, return_rule=True)`.

use regex::Regex;
use regex::RegexBuilder;

use odoo::prelude::*;

use super::converters::Converter;
use crate::routing_map::{Route, RouteArgs};

/// How a rule failed to match (`werkzeug.exceptions.NotFound`,
/// `MethodNotAllowed`, `RequestRedirect`, `WebsocketMismatch`, and the
/// converter `ValueError`s).
#[derive(Debug)]
pub enum MatchError {
    /// `NotFound`: no rule matched the path.
    NotFound,
    /// `MethodNotAllowed`: some rule matched the path but not the method;
    /// carries the union of the allowed methods (the `Allow` header).
    MethodNotAllowed(Vec<String>),
    /// `RequestRedirect`: the request should be redirected to the given
    /// location (a trailing-slash fix of a strict rule or a `redirect_to`).
    Redirect(String),
    /// `WebsocketMismatch`: the path matched a websocket rule with a plain
    /// request or the other way around (HTTP 400).
    WebsocketMismatch,
    /// A converter refused the matched text (`ValueError` in Python, e.g. a
    /// bad `<model:...>` slug); the error is the one to render.
    Conversion(OdooError),
}

impl MatchError {
    /// The HTTP status of the error (`HTTPException.code`); the redirect is
    /// werkzeug's 308 `RequestRedirect`.
    pub fn http_status(&self) -> u16 {
        match self {
            MatchError::NotFound => 404,
            MatchError::MethodNotAllowed(_) => 405,
            MatchError::Redirect(_) => 308,
            MatchError::WebsocketMismatch => 400,
            MatchError::Conversion(error) => error.http_status(),
        }
    }
}

impl std::fmt::Display for MatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MatchError::NotFound => {
                write!(f, "404 Not Found: The requested URL was not found on the server.")
            }
            MatchError::MethodNotAllowed(methods) => {
                write!(
                    f,
                    "405 Method Not Allowed: The method is not allowed for the requested URL. Allow: {}",
                    methods.join(", ")
                )
            }
            MatchError::Redirect(location) => write!(f, "308 Permanent Redirect: redirect to {location}"),
            MatchError::WebsocketMismatch => write!(f, "400 Bad Request: WebSocket request expected"),
            MatchError::Conversion(error) => write!(f, "{error}"),
        }
    }
}

/// One entry of a routing map: the werkzeug `Rule`, with the endpoint of
/// odoo's routing map (`rule.endpoint` is the merged [`Route`]).
#[derive(Clone)]
pub struct Rule {
    /// The url pattern as written (`/web/item/<int:id>`).
    pub url: String,
    /// `rule.endpoint`: the route serving the rule.
    pub endpoint: Route,
    /// The allowed methods (`Rule(methods=...)`); `None` means all of them.
    /// `HEAD` is not implicitly added (werkzeug does not add it either).
    pub methods: Option<Vec<String>>,
    /// `Rule(strict_slashes=...)`, resolved against the map's default.
    pub strict_slashes: bool,
    /// `Rule(merge_slashes=...)`. Odoo sets `False` on every rule
    /// (router.py:225, ir_http.py:532).
    pub merge_slashes: bool,
    /// `Rule(host=...)`: the rule only matches this (literal, lowercased)
    /// host. The host converters of werkzeug are not ported (see the status
    /// file).
    pub host: Option<String>,
    /// `Rule(redirect_to=...)`: when the rule matches, redirect there
    /// (`%(variable)s` placeholders are filled with the bound arguments).
    pub redirect_to: Option<String>,
    /// `Rule(defaults=...)`: values bound when the rule matches without them.
    pub defaults: Object,
    /// `Rule(websocket=...)`: only websocket requests (`method = 'WEBSOCKET'`
    /// in werkzeug) match a websocket rule.
    pub websocket: bool,
    /// `Rule(build_only=...)`: only used to build URLs, never matched.
    pub build_only: bool,
    /// The compiled regex of the rule (`Rule._regex`).
    regex: Regex,
    /// The converter of every dynamic part, by variable name.
    converters: indexmap::IndexMap<String, Converter>,
}

impl Rule {
    /// `Rule(url, endpoint=endpoint, **routing)`: `routing` is the
    /// `submap(endpoint.routing, ROUTING_KEYS)` of the route (the values the
    /// matcher uses), and `strict_slashes_default` is the map's
    /// `strict_slashes` (`None` on the rule means "the map's value").
    pub fn new(
        url: &str,
        endpoint: Route,
        routing: &Object,
        converters: &indexmap::IndexMap<String, Converter>,
        strict_slashes_default: bool,
    ) -> OdooResult<Rule> {
        let get = |key: &str| routing.get(key);
        let methods = match get("methods") {
            None | Some(Value::Null) => None,
            Some(Value::Array(values)) => Some(
                values
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_uppercase))
                    .collect(),
            ),
            Some(value) => {
                return Err(OdooError::internal(format!("invalid rule methods: {value}")))
            }
        };
        let strict_slashes = match get("strict_slashes") {
            None | Some(Value::Null) => strict_slashes_default,
            Some(value) => value.is_truthy(),
        };
        let host = get("host").and_then(Value::as_str).map(|host| host.to_lowercase());
        let redirect_to = get("redirect_to").and_then(Value::as_str).map(str::to_string);
        let defaults = match get("defaults") {
            None | Some(Value::Null) => Object::new(),
            Some(value) => value
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal(format!("invalid rule defaults: {value}")))?,
        };
        let websocket = get("websocket").is_some_and(Value::is_truthy);
        let build_only = get("build_only").is_some_and(Value::is_truthy);

        let mut rule = Rule {
            url: url.to_string(),
            endpoint,
            methods,
            strict_slashes,
            merge_slashes: true,
            host,
            redirect_to,
            defaults,
            websocket,
            build_only,
            regex: Regex::new(r"^$").unwrap(),
            converters: indexmap::IndexMap::new(),
        };
        rule.compile(converters)?;
        Ok(rule)
    }

    /// `Rule._compile()`: parse the rule string, bind the converters and build
    /// the anchored regex.
    fn compile(
        &mut self,
        map_converters: &indexmap::IndexMap<String, Converter>,
    ) -> OdooResult<()> {
        let url: &str = self.url.as_str();
        // the trailing slash is handled after the body
        let (body, trailing_slash) = if url.len() > 1 && url.ends_with('/') {
            (&url[..url.len() - 1], true)
        } else {
            (url, false)
        };

        let mut pattern = String::from("^");
        let mut converters = indexmap::IndexMap::new();
        let mut rest = body;
        while let Some(start) = rest.find('<') {
            let (static_part, after) = rest.split_at(start);
            pattern.push_str(&regex::escape(static_part));
            let end = after
                .find('>')
                .ok_or_else(|| OdooError::internal(format!("invalid rule {url:?}: unclosed placeholder")))?;
            let placeholder = &after[1..end];
            rest = &after[end + 1..];

            // `<converter(arg,key=value):variable>` or `<variable>`
            let (converter_spec, variable) = match placeholder.split_once(':') {
                Some((spec, variable)) => (spec, variable),
                None => ("", placeholder),
            };
            let (name, args, kwargs) = parse_converter_spec(converter_spec)?;
            let name = if name.is_empty() { "default" } else { &name };
            let converter = map_converters
                .get(name)
                .ok_or_else(|| {
                    OdooError::internal(format!("unknown converter {name:?} in rule {url:?}"))
                })?
                .for_rule(args, kwargs);
            // the regex group name must be a Rust identifier
            let valid_name = !variable.is_empty()
                && variable.chars().enumerate().all(|(i, c)| {
                    c == '_'
                        || (if i == 0 {
                            c.is_ascii_alphabetic()
                        } else {
                            c.is_ascii_alphanumeric()
                        })
                });
            if !valid_name {
                return Err(OdooError::internal(format!(
                    "invalid variable name {variable:?} in rule {url:?}"
                )));
            }
            if converters.contains_key(variable) {
                return Err(OdooError::internal(format!(
                    "duplicate variable {variable:?} in rule {url:?}"
                )));
            }
            pattern.push_str(&format!("(?P<{variable}>{})", converter.regex));
            converters.insert(variable.to_string(), converter);
        }
        pattern.push_str(&regex::escape(rest));

        // strict_slashes=False matches both `/foo` and `/foo/`; a strict rule
        // matches exactly as written (the redirect is handled in `match`).
        if self.strict_slashes {
            if trailing_slash {
                pattern.push('/');
            }
        } else {
            pattern.push_str("/?");
        }
        pattern.push('$');

        self.regex = RegexBuilder::new(&pattern)
            .case_insensitive(false)
            .build()
            .map_err(|e| OdooError::internal(format!("invalid rule {url:?}: {e}")))?;
        self.converters = converters;
        Ok(())
    }

    /// The variable names bound by the rule, in rule order.
    pub fn variables(&self) -> Vec<&str> {
        self.converters.keys().map(String::as_str).collect()
    }
}

/// The `<name(arg,...,key=value):variable>` spec of a placeholder: the
/// converter name, its positional arguments and keyword arguments. An empty
/// spec (a bare `<variable>`) selects the `default` converter.
fn parse_converter_spec(
    spec: &str,
) -> OdooResult<(String, Vec<String>, indexmap::IndexMap<String, String>)> {
    if spec.is_empty() {
        return Ok((String::new(), Vec::new(), indexmap::IndexMap::new()));
    }
    let (name, args_str) = match spec.split_once('(') {
        Some((name, rest)) => {
            let args_str = rest
                .strip_suffix(')')
                .ok_or_else(|| OdooError::internal(format!("invalid converter spec {spec:?}")))?;
            (name.to_string(), args_str.to_string())
        }
        None => (spec.to_string(), String::new()),
    };
    let mut args = Vec::new();
    let mut kwargs = indexmap::IndexMap::new();
    if !args_str.is_empty() {
        for part in split_converter_args(&args_str) {
            match part.split_once('=') {
                // `key=value` -- but not `<=` inside an expression; werkzeug
                // does the same naive split for its converters
                Some((key, value)) if key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => {
                    kwargs.insert(key.trim().to_string(), value.trim().to_string());
                }
                _ => args.push(part.trim().to_string()),
            }
        }
    }
    Ok((name, args, kwargs))
}

/// Split the argument list of a converter spec on commas (no quoting support,
/// like werkzeug's `Rule` parsing).
fn split_converter_args(args: &str) -> Vec<String> {
    args.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

/// The routing map of one database or of the database-free environment (the
/// werkzeug `Map`): the rules in insertion order, `strict_slashes` default.
///
/// werkzeug sorts the rules by complexity before matching; the port keeps the
/// insertion order (odoo adds the rules module by module, and conflicts are
/// resolved by that order -- see the status file).
#[derive(Clone)]
pub struct RoutingMap {
    /// `Map(strict_slashes=...)`: the default of the rules without their own
    /// value. Odoo always builds its maps with `False`.
    pub strict_slashes: bool,
    /// The rules, in insertion order (`Map._rules` after `_update()`).
    pub rules: Vec<Rule>,
}

impl RoutingMap {
    /// `Map(strict_slashes=...)`.
    pub fn new(strict_slashes: bool) -> RoutingMap {
        RoutingMap { strict_slashes, rules: Vec::new() }
    }

    /// `Map.add(rule)`: build the rule for `(url, endpoint)` from the routing
    /// keys of the endpoint (`submap(endpoint.routing, ROUTING_KEYS)`), with
    /// `merge_slashes = False` like every odoo rule.
    pub fn add(
        &mut self,
        url: &str,
        endpoint: Route,
        converters: &indexmap::IndexMap<String, Converter>,
    ) -> OdooResult<()> {
        let mut routing = Object::new();
        for key in super::ROUTING_KEYS {
            if let Some(value) = endpoint.routing.get(*key) {
                routing.insert(key.to_string(), value.clone());
            }
        }
        // router.py:222-223: the OPTIONS method is added to the rule of every
        // route that does not already accept it
        if let Some(Value::Array(methods)) = routing.get_mut("methods") {
            let has_options = methods
                .iter()
                .any(|m| m.as_str().is_some_and(|m| m.eq_ignore_ascii_case("OPTIONS")));
            if !has_options {
                methods.push(Value::from("OPTIONS"));
            }
        }
        let mut rule = Rule::new(url, endpoint, &routing, converters, self.strict_slashes)?;
        // `rule.merge_slashes = False` (router.py:225)
        rule.merge_slashes = false;
        self.rules.push(rule);
        Ok(())
    }

    /// `Map.bind_to_environ(environ).match(path_info, return_rule=True)`:
    /// match a request method and path, return the endpoint and the arguments
    /// it binds. The kwargs of the [`RouteArgs`] are empty here -- the
    /// query/form parameters are merged by the dispatcher.
    ///
    /// - `method`: the HTTP method (`'WEBSOCKET'` for websocket requests, as
    ///   werkzeug does);
    /// - `path`: the `PATH_INFO` (the port percent-decodes it, like the WSGI
    ///   server does before werkzeug sees it);
    /// - `server_name`: the host of the request, for the rules with a `host`
    ///   (`None` skips the host rules).
    pub fn match_route(
        &self,
        method: &str,
        path: &str,
        server_name: Option<&str>,
    ) -> Result<(Route, RouteArgs), MatchError> {
        let method = method.to_uppercase();
        // `PATH_INFO` is decoded by the WSGI server before werkzeug; the
        // router hands us the raw (percent-encoded) path of the URI.
        let path = percent_encoding::percent_decode_str(path)
            .decode_utf8()
            .map(|decoded| decoded.to_string())
            .unwrap_or_else(|_| path.to_string());

        let mut have_match_for: indexmap::IndexSet<String> = indexmap::IndexSet::new();
        let mut websocket_mismatch = false;

        for rule in &self.rules {
            if rule.build_only {
                continue;
            }
            // the host of the rule must match (werkzeug compiles it into the
            // rule regex; the port compares literally)
            if let Some(rule_host) = &rule.host {
                match server_name {
                    None => continue,
                    Some(server_name) => {
                        let server_name = server_name.to_lowercase();
                        let server_name = server_name
                            .split_once(':')
                            .map_or(server_name.as_str(), |(host, _)| host);
                        if rule_host != server_name {
                            continue;
                        }
                    }
                }
            }
            // merge_slashes=True redirects `//` paths to the merged one;
            // odoo's rules are all merge_slashes=False so this is inert
            if rule.merge_slashes && path.contains("//") {
                let merged = collapse_slashes(&path);
                if merged != path {
                    return Err(MatchError::Redirect(merged));
                }
            }

            let Some(captures) = rule.regex.captures(&path) else {
                // a strict rule matched up to its trailing slash: werkzeug
                // redirects to the canonical form
                if rule.strict_slashes {
                    if let Some(location) = trailing_slash_fix(rule, &path) {
                        return Err(MatchError::Redirect(location));
                    }
                }
                continue;
            };

            // the path matched: the method must be allowed too
            if let Some(methods) = &rule.methods {
                if !methods.iter().any(|m| m.eq_ignore_ascii_case(&method)) {
                    have_match_for.extend(methods.iter().cloned());
                    continue;
                }
            }
            // websocket rules only serve websocket requests and the other way
            // around (werkzeug's `WebsocketMismatch`)
            if rule.websocket != (method == "WEBSOCKET") {
                websocket_mismatch = true;
                continue;
            }

            // bind the converters (`rule.match` -> `to_python` of each group)
            let mut args = Object::new();
            for (variable, converter) in &rule.converters {
                let value = match captures.name(variable) {
                    Some(text) => text.as_str(),
                    None => continue,
                };
                let bound = (converter.to_python)(value, converter).map_err(MatchError::Conversion)?;
                args.insert(variable.clone(), bound);
            }
            // `Rule(defaults=...)`: values bound when the rule matches without
            // them
            for (key, value) in &rule.defaults {
                args.entry(key.clone()).or_insert_with(|| value.clone());
            }
            // `Rule(redirect_to=...)`: redirect instead of serving
            if let Some(target) = &rule.redirect_to {
                return Err(MatchError::Redirect(fill_redirect_target(target, &args)));
            }
            return Ok((
                rule.endpoint.clone(),
                RouteArgs { path: args, kwargs: Object::new() },
            ));
        }

        if websocket_mismatch {
            return Err(MatchError::WebsocketMismatch);
        }
        if !have_match_for.is_empty() {
            let mut methods: Vec<String> = have_match_for.into_iter().collect();
            methods.sort();
            return Err(MatchError::MethodNotAllowed(methods));
        }
        Err(MatchError::NotFound)
    }
}

/// Collapse runs of slashes (`merge_slashes=True` redirect target).
fn collapse_slashes(path: &str) -> String {
    let mut merged = String::with_capacity(path.len());
    let mut previous_was_slash = false;
    for c in path.chars() {
        if c == '/' {
            if previous_was_slash {
                continue;
            }
            previous_was_slash = true;
        } else {
            previous_was_slash = false;
        }
        merged.push(c);
    }
    merged
}

/// The canonical location a strict rule redirects to when the path differs
/// only by the trailing slash (`RequestSlash` / `RequestPath` in werkzeug).
fn trailing_slash_fix(rule: &Rule, path: &str) -> Option<String> {
    let rule_body = rule.url.strip_suffix('/').unwrap_or(&rule.url);
    if rule.url.ends_with('/') && path == rule_body {
        // request `/foo` for the rule `/foo/`: redirect to `/foo/`
        return Some(rule.url.clone());
    }
    if !rule.url.ends_with('/') && path == format!("{}/", rule.url) {
        // request `/foo/` for the rule `/foo`: redirect to `/foo`
        return Some(rule.url.clone());
    }
    None
}

/// `rule.redirect_to % args`: fill the `%(variable)s` placeholders of the
/// redirect target with the bound arguments; unknown placeholders are kept
/// (werkzeug swallows the `TypeError`).
fn fill_redirect_target(target: &str, args: &Object) -> String {
    if !target.contains("%(") {
        return target.to_string();
    }
    let mut out = target.to_string();
    for (key, value) in args {
        let placeholder = format!("%({key})s");
        if out.contains(&placeholder) {
            out = out.replace(&placeholder, &value.to_string());
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::response::Response;
    use crate::routing_map::converters;
    use crate::routing_map::{Auth, Readonly, RouteType};
    use std::sync::Arc;

    /// A route for the tests: `handler` is never called. The methods land in
    /// the routing mapping too — the rule table reads them from there, like
    /// the Python `endpoint.routing` does.
    fn route(path: &'static str, methods: &'static [&'static str]) -> Route {
        let mut routing = Object::new();
        if !methods.is_empty() {
            routing.insert(
                "methods".into(),
                Value::from(methods.iter().map(|method| method.to_string()).collect::<Vec<_>>()),
            );
        }
        Route {
            path,
            methods,
            type_: RouteType::Http,
            auth: Auth::None,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing,
            handler: Arc::new(|_req: &crate::requestlib::Request, _args: RouteArgs| {
                Box::pin(async { Err::<Response, _>(OdooError::internal("handler must not be called")) })
                    as crate::routing_map::BoxedHandler<'_>
            }),
        }
    }

    /// Give the route of the tests some routing values on the endpoint, since
    /// `RoutingMap::add` reads the ROUTING_KEYS from it.
    fn route_with_routing(path: &'static str, routing: Object) -> Route {
        let mut route = route(path, &[]);
        route.routing = routing;
        route
    }

    fn map_with(routes: Vec<Route>) -> RoutingMap {
        let mut map = RoutingMap::new(false);
        let converters = converters::default_converters();
        for route in routes {
            let url = route.path;
            map.add(url, route, &converters).unwrap();
        }
        map
    }

    #[test]
    fn test_simple_match() {
        let map = map_with(vec![route("/web/login", &["GET"]), route("/web/login/local", &[])]);
        let (endpoint, args) = map.match_route("GET", "/web/login", None).unwrap();
        assert_eq!(endpoint.path, "/web/login");
        assert!(args.path.is_empty());
        assert!(args.kwargs.is_empty());

        // the longer rule wins for its own path
        let (endpoint, _) = map.match_route("POST", "/web/login/local", None).unwrap();
        assert_eq!(endpoint.path, "/web/login/local");

        // unknown path
        assert!(matches!(map.match_route("GET", "/nope", None), Err(MatchError::NotFound)));

        // no method mismatch on rules without methods
        assert!(map.match_route("PUT", "/web/login/local", None).is_ok());
    }

    /// `<int:id>` binds an integer, `<string:name>` and the bare `<name>` bind
    /// text without slashes, `<path:rest>` matches slashes too.
    #[test]
    fn test_converters() {
        let map = map_with(vec![
            route("/item/<int:id>", &[]),
            route("/tag/<string:name>", &[]),
            route("/page/<name>", &[]),
            route("/static/<path:rest>", &[]),
        ]);
        let (endpoint, args) = map.match_route("GET", "/item/42", None).unwrap();
        assert_eq!(endpoint.path, "/item/<int:id>");
        assert_eq!(args.path.get("id"), Some(&Value::from(42)));

        // a negative id does not match the unsigned default converter
        assert!(matches!(map.match_route("GET", "/item/-1", None), Err(MatchError::NotFound)));

        let (_, args) = map.match_route("GET", "/tag/odoo", None).unwrap();
        assert_eq!(args.path.get("name"), Some(&Value::from("odoo")));
        // a string converter does not match slashes
        assert!(matches!(map.match_route("GET", "/tag/a/b", None), Err(MatchError::NotFound)));

        let (_, args) = map.match_route("GET", "/page/x", None).unwrap();
        assert_eq!(args.path.get("name"), Some(&Value::from("x")));

        let (_, args) = map.match_route("GET", "/static/a/b/c.js", None).unwrap();
        assert_eq!(args.path.get("rest"), Some(&Value::from("a/b/c.js")));
    }

    /// `strict_slashes=False`: both forms of the trailing slash match, no
    /// redirect.
    #[test]
    fn test_strict_slashes_false() {
        let map = map_with(vec![route("/web/login", &[]), route("/web/logout/", &[])]);
        assert!(map.match_route("GET", "/web/login", None).is_ok());
        assert!(map.match_route("GET", "/web/login/", None).is_ok());
        assert!(map.match_route("GET", "/web/logout", None).is_ok());
        assert!(map.match_route("GET", "/web/logout/", None).is_ok());
    }

    /// `strict_slashes=True`: only the written form matches, the other one
    /// redirects.
    #[test]
    fn test_strict_slashes_true() {
        let mut map = RoutingMap::new(true);
        let converters = converters::default_converters();
        map.add("/strict/", route("/strict/", &[]), &converters).unwrap();
        map.add("/plain", route("/plain", &[]), &converters).unwrap();

        assert!(map.match_route("GET", "/strict/", None).is_ok());
        assert!(map.match_route("GET", "/plain", None).is_ok());

        assert!(matches!(
            map.match_route("GET", "/strict", None),
            Err(MatchError::Redirect(location)) if location == "/strict/"
        ));
        assert!(matches!(
            map.match_route("GET", "/plain/", None),
            Err(MatchError::Redirect(location)) if location == "/plain"
        ));
    }

    /// `methods`: a wrong method gives 405 with the union of the allowed
    /// methods; `OPTIONS` is added by `RoutingMap::add` like odoo does.
    #[test]
    fn test_methods() {
        let map = map_with(vec![route("/web/login", &["GET", "POST"])]);
        assert!(map.match_route("GET", "/web/login", None).is_ok());
        let error = map.match_route("DELETE", "/web/login", None).err().expect("expected a 405");
        assert_eq!(error.http_status(), 405);
        let MatchError::MethodNotAllowed(allowed) = error else {
            panic!("not a 405");
        };
        assert!(allowed.contains(&"GET".to_string()));
        assert!(allowed.contains(&"POST".to_string()));
        // RoutingMap::add appended OPTIONS to the rule methods
        assert!(allowed.contains(&"OPTIONS".to_string()));

        // two rules matching the same path with different methods: the union
        let map = map_with(vec![route("/x", &["GET"]), route("/x", &["POST"])]);
        let error = map.match_route("PUT", "/x", None).err().expect("expected a 405");
        let MatchError::MethodNotAllowed(allowed) = error else {
            panic!("not a 405");
        };
        assert_eq!(allowed, vec!["GET", "OPTIONS", "POST"]);
    }

    /// `host`: a rule with a host only matches that host.
    #[test]
    fn test_host() {
        let mut map = RoutingMap::new(false);
        let converters = converters::default_converters();
        let mut routing = Object::new();
        routing.insert("host".into(), Value::from("odoo.example.com"));
        map.add("/h", route_with_routing("/h", routing), &converters).unwrap();
        map.add("/p", route("/p", &[]), &converters).unwrap();

        assert!(
            matches!(map.match_route("GET", "/h", Some("other.example.com")), Err(MatchError::NotFound))
        );
        let (endpoint, _) = map.match_route("GET", "/h", Some("odoo.example.com:8069")).unwrap();
        assert_eq!(endpoint.path, "/h");
        // the plain rules are unaffected
        assert!(map.match_route("GET", "/p", Some("other.example.com")).is_ok());
    }

    /// `redirect_to`: matching the rule redirects, `%(name)s` placeholders are
    /// filled.
    #[test]
    fn test_redirect_to() {
        let mut map = RoutingMap::new(false);
        let converters = converters::default_converters();
        let mut routing = Object::new();
        routing.insert("redirect_to".into(), Value::from("/new/%(id)s"));
        map.add("/old/<int:id>", route_with_routing("/old/<int:id>", routing), &converters).unwrap();
        let error = map.match_route("GET", "/old/7", None).err().expect("expected a redirect");
        let MatchError::Redirect(location) = error else {
            panic!("not a redirect");
        };
        assert_eq!(location, "/new/7");
    }

    /// `defaults`: bound when the rule matches without them.
    #[test]
    fn test_defaults() {
        let mut map = RoutingMap::new(false);
        let converters = converters::default_converters();
        let mut routing = Object::new();
        routing.insert("defaults".into(), v!({"page": 1}));
        map.add("/list/<int:id>", route_with_routing("/list/<int:id>", routing), &converters).unwrap();
        let (_, args) = map.match_route("GET", "/list/3", None).unwrap();
        assert_eq!(args.path.get("id"), Some(&Value::from(3)));
        assert_eq!(args.path.get("page"), Some(&Value::from(1)));
    }

    /// `merge_slashes=False`: the paths match literally, `//` is not merged.
    #[test]
    fn test_merge_slashes_false() {
        let map = map_with(vec![route("/a//b", &[])]);
        assert!(map.match_route("GET", "/a//b", None).is_ok());
        assert!(matches!(map.match_route("GET", "/a/b", None), Err(MatchError::NotFound)));
    }

    /// The port percent-decodes the path before matching, like the WSGI
    /// `PATH_INFO`.
    #[test]
    fn test_percent_decoded_path() {
        let map = map_with(vec![route("/caf\u{e9}/menu", &[])]);
        let (endpoint, _) = map.match_route("GET", "/caf%C3%A9/menu", None).unwrap();
        assert_eq!(endpoint.path, "/caf\u{e9}/menu");
    }

    /// `build_only` rules are never matched.
    #[test]
    fn test_build_only() {
        let mut map = RoutingMap::new(false);
        let converters = converters::default_converters();
        let mut routing = Object::new();
        routing.insert("build_only".into(), Value::from(true));
        map.add("/built", route_with_routing("/built", routing), &converters).unwrap();
        assert!(matches!(map.match_route("GET", "/built", None), Err(MatchError::NotFound)));
    }

    /// The `websocket` flag: a websocket rule only serves `WEBSOCKET`
    /// requests.
    #[test]
    fn test_websocket_rules() {
        let mut map = RoutingMap::new(false);
        let converters = converters::default_converters();
        let mut routing = Object::new();
        routing.insert("websocket".into(), Value::from(true));
        map.add("/websocket", route_with_routing("/websocket", routing), &converters).unwrap();
        map.add("/plain", route("/plain", &[]), &converters).unwrap();

        assert!(matches!(
            map.match_route("GET", "/websocket", None),
            Err(MatchError::WebsocketMismatch)
        ));
        let (endpoint, _) = map.match_route("WEBSOCKET", "/websocket", None).unwrap();
        assert_eq!(endpoint.path, "/websocket");
        // a plain rule does not serve websocket requests
        assert!(matches!(
            map.match_route("WEBSOCKET", "/plain", None),
            Err(MatchError::WebsocketMismatch)
        ));
    }

    /// Converter arguments and the `any` converter.
    #[test]
    fn test_converter_args() {
        let mut map = RoutingMap::new(false);
        let converters = converters::default_converters();
        map.add("/p/<any(home,about):page>", route("/p/<any(home,about):page>", &[]), &converters)
            .unwrap();
        map.add("/n/<int(min=1):n>", route("/n/<int(min=1):n>", &[]), &converters).unwrap();

        assert!(map.match_route("GET", "/p/home", None).is_ok());
        assert!(matches!(map.match_route("GET", "/p/other", None), Err(MatchError::NotFound)));

        assert!(map.match_route("GET", "/n/1", None).is_ok());
        // min=1: the regex matches 0 but the conversion refuses it
        assert!(matches!(map.match_route("GET", "/n/0", None), Err(MatchError::Conversion(_))));
    }
}
