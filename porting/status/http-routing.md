# http-routing
- Crate: odoo-http (unit crate `porting/tmp/units/http-routing`)
- Source: odoo/http/routing_map.py, odoo/http/router.py
- Status: complete (every symbol of the two files ported; the remaining gaps
  are the `todo!()`s listed below — the module loader hook, `db_list`'s
  database enumeration and the ORM-calling-convention response hooks)
- Verification: `u.cmd http-routing check` — zero errors, zero warnings;
  `u.cmd http-routing test --lib` — 146 passed, 0 failed, 1 ignored (see
  Tests). The full `u.cmd http-routing test` (with doctests) is blocked by
  ONE failing doctest in `dispatcher.rs` (unit http-dispatch, not this
  unit's file): the rst `.. code-block:` at dispatcher.rs:286 is indented, so
  rustdoc compiles it as Rust. The integrator fences it (```text) and the
  whole suite is green. `u.cmd http-session test --no-run` compiles again
  (the http_route! macro it was choking on is fixed).

## Ported
- routing_map.rs (entry) + routing_map/converters.rs, routing_map/rules.rs,
  routing_map/macros.rs, routing_map/tests.rs:
  - the contract types of the file header kept verbatim (`RouteArgs`,
    `RouteType`, `Auth`, `Readonly`, `BoxedHandler`, `Handler`, `Route` and
    `routing_dict()`; the only additions are `Auth::parse`, a `Debug` impl
    for `Readonly` and the extended doc of `Route.routing`);
  - `ROUTING_KEYS` (+ `submap_routing_keys`, the `submap(endpoint.routing,
    ROUTING_KEYS)` of router.py/ir_http.py);
  - `Controller`: Python's class registry as data — the routes of every
    addon grouped by module (`Controller::register` /
    `Controller::children_classes()` over a global
    `CHILDREN_CLASSES: OnceLock<RwLock<IndexMap<String, Vec<Route>>>>`);
    `Controller::env()` = `request_opt().map(|r| r.env().ok()).flatten()`;
  - the `route` decorator: `RoutingOpts` (the decorator arguments, a dict of
    `OptValue` + the typed `cors` / callable `readonly_fn` / `function`
    display name) and `route(paths, routing, handler) -> Vec<Route>` with the
    sanitization verbatim (`type='json'` → `jsonrpc` deprecation warning, the
    dispatcher-type assert (`panic!("@route(type=...) is not one of ...")`),
    `routes` from the paths, the deprecated `method` → `methods` warning,
    `auth='bearer'` → `save_session=False` default + `bearer_scope` assert,
    the im_livechat `force_guest` assert);
  - the `http_route!` macro (the decorator usage): wraps the body of
    `async fn(req: &Request, args: RouteArgs) -> OdooResult<Response>` in a
    `Handler` with the `route_wrapper` semantics — `filter_kwargs` against a
    declared `kwargs = (a, b)` clause (the accepted parameters, right after
    the paths), the "called ignoring args" warning, and `Response::load` for
    `type='http'` results; expands to a function named after the endpoint
    returning its sanitized `Route`s;
  - the werkzeug machinery the file needs: the path converters
    (`converters.rs`: `default_converters()` = the werkzeug
    `DEFAULT_CONVERTERS` shapes (default/string/any/path/int/float/uuid,
    `to_python` with the fixed_digits/min/max checks, `any` alternation) and
    `base_converters()` = the `ir.http._get_converters` additions (signed
    int, model/models with `todo!` to_python));
  - the rule table (`rules.rs`): `Rule` (the ROUTING_KEYS-driven settings,
    `merge_slashes=False` like every odoo rule, the compiled anchored regex
    with the optional trailing slash of `strict_slashes=False`), `RoutingMap`
    (`new`/`add` — `add` appends `OPTIONS` to the rule methods like
    router.py:222 does — and `match_route(method, path, server_name) ->
    Result<(Route, RouteArgs), MatchError>`: percent-decoded PATH_INFO
    semantics, converter binding (`to_python`), defaults, redirect_to with
    `%(var)s` filling, host matching, websocket rules, strict_slashes
    redirects, `MethodNotAllowed` with the union of the allowed methods,
    `NotFound`, `WebsocketMismatch`, `Conversion(OdooError)`);
  - `_check_and_complete_route_definition` (`MergedRouting` + the function:
    the type pinned by the first method of the chain with the "changes the
    route type" warning, the readonly-mode check with the "made the route
    ... altough" warning (Python's typo kept) and the callable-readonly
    escape, then `update()` per-key presence semantics);
  - `_generate_routing_rules(modules, nodb_only, converters)`: the `''`+
    `modules` candidates in module order, the override chains grouped by
    path (docs/HTTP_DESIGN.md §3 — a later addon's route with the same path
    extends the earlier one, the most-derived handler serves), the `routes`
    emptiness skip, the `nodb_only` auth filter, and the endpoint carrying
    the merged routing (`endpoint.routing` = the merged dict, like the
    Python `Endpoint`).
- router.rs (+ router/tests.rs):
  - `db_filter(dbs, host)`: the `%h`/`%d` substitution (host = port-stripped
    then `www.`-stripped, domain = first label), `re.match` anchoring, the
    invalid-regex error, the `db_name` intersection branch (sorted,
    deduplicated), the request-host fallback; `db_list` (see Not ported);
  - `dispatch_rpc(service, method, args)` with the §6 hook:
    `trait RpcServices` (boxed-Send-future `call`, object-safe),
    `set_rpc_services` / `rpc_services()` over a `OnceLock`, the
    object/common service check with the Python ValueError message;
  - `RegistryError` as a message prefix on `OdooError::Internal`
    (`registry_error`/`is_registry_error`) + the ReadOnlySqlTransaction
    check (SQLSTATE 25006);
  - `Application`: `initialize` (todo, see Not ported), `static_path` (the
    addons-path search for `<module>/static` + `MODULE_NAME_RE`), 
    `get_static_file` (the urlparse/normcase/normpath 4-segment split, the
    netloc checks, the `file_path` containment), `nodb_routing_map`
    (`OnceLock` cached, `''` + server_wide_modules, nodb_only),
    `get_db_router` (the nodb map, or the per-db map built from the registry
    modules + server_wide_modules sorted, cached like the ir.http ormcache),
    `set_csp`, `serve` (the `__call__` port: ProxyFix when `proxy_mode`, the
    body buffered under `DEFAULT_MAX_CONTENT_LENGTH` with the 413 page, the
    whole tree inside `with_request`, the RegistryError fallback with the
    `logout` + ensure_db-path reroute, the `except Exception` logging and
    the `dispatcher.handle_error` rendering), the tower `Service` impl on
    the `ApplicationService(Arc<Application>)` newtype;
  - `serve_static` (the `/static/` partition, `safe_join`, the
    `session.debug` 'assets' + wkhtmltopdf user-agent check, the
    `STATIC_CACHE`/0 max_age through `Stream::from_path(..., public=true)`,
    `set_csp`, the OSError → NotFound mapping);
  - `serve_nodb` (the nodb map match, the dispatcher selection + pre/dispatch/
    post pipeline, the 404 without the not_found_nodb.html page, see
    Deviations);
  - `serve_db` (the registry + RO cursor + `Environment::new`, the
    `ir.http._get_host_id_from_domain` host_id context, the match through
    `get_db_router` standing in for `ir.http._match`, `_set_request_dispatcher`,
    the readonly/rw cursor dance with the ReadOnlySqlTransaction retry-on-RW,
    the 503 abort, the RW `Environment` rebuild, the `finally` cursor close);
  - `_get_profiler_context_manager` (the profile_session/expiration
    comparison, set_profiling/websocket/evented branches, the
    `odoo_tools::profiler::Profiler` + `Nested` context manager; the
    `odoo.evented` global as `router::EVENTED: AtomicBool`);
  - `_set_session_and_dbname` (the session_id cookie → `session_store().get`,
    the `get_default_session` setdefaults, the context lang default, the
    session-db / `X-Odoo-Database` / monodb branches, the Forbidden on the
    cookie+header conflict, the dbfilter-rejects logout, `request.db`/`session`
    wiring);
  - `_set_request_dispatcher` (the `dispatchers()` registry, the
    `is_cors_preflight` + compatibility check, the UnsupportedMediaType 415
    response with the `Accept` header of the dispatcher mimetypes);
  - `_update_served_exception` (the concealment call; the error_response
    attachment is unrepresentable, see Deviations);
  - `_serve_ir_http_fallback` (the params, `_authenticate_explicit`, the
    `_serve_fallback` truthiness, the no-fallback 404);
  - `serve_ir_http` (`_authenticate`/`_pre_dispatch` through the ir.http
    model with the routing-dict convention, the dispatcher dispatch +
    `_post_dispatch` = `dispatcher.post_dispatch` as base implements it);
  - the werkzeug/stdlib helpers: `safe_join`, `normpath_normcase`,
    `split_url_netloc_path`, `forwarded_last` (ProxyFix x_for/x_host),
    the 413/503/werkzeug-style error pages.

## Not ported (todo!() in code)
- `router.rs` `Application::initialize` — router.py:170 uses
  `odoo.modules.module.initialize_sys_path` (unit modules-graph) and
  `odoo.service.server.load_server_wide_modules` (unit service-server);
  both are server-start steps of other units.
- `router.rs` `db_list` — router.py:83 uses `odoo.modules.db.list_dbs`
  (unit modules-db, crate odoo-modules is not a dependency of this unit's
  build). The OperationalError → `[]` catch is documented at the call.
- `router.rs` `serve_ir_http_fallback` — router.py:586: when
  `ir.http._serve_fallback` returns a truthy response, the ORM calling
  convention cannot carry a `Response` back (same shape problem as
  `ir.http._redirect`, docs/HTTP_DESIGN.md §4) — `todo!` until the
  integrator adds a response hook. The no-fallback 404 works.
- `routing_map/converters.rs` `base_converters()` — the `to_python` of the
  `model` / `models` converters (ir_http.py:118/135) browses records
  through the request environment (`env[model].browse(ir.http._unslug(..))`);
  a synchronous `Converter::to_python` cannot await the ORM — `todo!` for
  the two converters (the regexes work, so `<model(...):...>` rules
  compile and match).
- `router.rs` `serve_db` — the `retrying(serve_func, env)` calls run the
  serve function ONCE: `crate::retrying` (unit http-dispatch) is not ported
  yet, so the serialization-failure retry loop is a gap (documented at the
  call site).
- `router.rs` `serve_db` — `for layer in
  request.env.transaction.ormcaches__.values(): layer.update_parent()`:
  the transaction's ormcaches are private in odoo-orm (unit orm-*).

## Dropped (no Rust equivalent needed)
- `typing.TYPE_CHECKING` blocks, the `RoutingOpts`/`Endpoint` typing
  protocols (the port's `RoutingOpts` struct and `Route`/`Handler` types
  stand in).
- `threading.current_thread().url/.uid/.dbname/.cursor_mode/.req_ident`
  (router.py:274, 148-149, 421-434, 542) — no thread globals in the async
  port; the task-local request carries the identity, the RPC info is reset
  by the service implementations (odoo-service's `ModelRpcServices.call`).
- router.py:258-267 `ProxyFix(fake_app)` as a middleware — the environ
  rewrite is inlined in `serve` (Host + remote_addr from the last
  `X-Forwarded-*` value); the scheme rewrite has no consumer in the port.
- `functools.cached_property` → `OnceLock` fields.
- `inspect.getmembers`/`__subclasses__`/`type(...)` of
  `_generate_routing_rules` — the controllers are data
  (docs/HTTP_DESIGN.md §11); the leaf-class dance collapses into the
  path-keyed merge.
- The `alias` routing key — build-only alias rules have no URL builder in
  the port; `build_only` is ported (rules never match), `alias` is left in
  the routing mapping inert.

## Deviations from the Python behaviour
- werkzeug sorts rules by complexity before matching; the port matches in
  insertion order (odoo adds the rules module by module).
- werkzeug's `safe_join` only rejects `..` prefixes and absolute/drive
  paths; the port rejects EVERY `..` segment — strictly safer, so a URL
  containing an inner `..` that stays inside the module 404s instead of
  resolving.
- The `Route` contract cannot express "the decorator did not set `type` /
  `auth` / `readonly`" for routes built by hand (no Option fields): routes
  built by `route()`/the macro keep the presence in `Route.routing` (which
  therefore carries the standard routing keys, like the Python
  `endpoint.routing`); hand-built routes with an empty mapping have their
  typed fields projected as explicit values by `MergedRouting::from_route`.
- Same-path routes from DIFFERENT handler functions (Python: two methods of
  different controllers) are merged as an override chain by the path-keyed
  merge, and only the last-registered handler survives; werkzeug would keep
  two rules ordered by complexity. The same path with different METHODS in
  one handler is unaffected.
- `_set_session_and_dbname` cannot set `request.db = None` (http-core's
  Request has no unset): "no database" is the empty string, treated falsy
  everywhere the router reads it.
- `serve_nodb`'s NotFound no longer embeds `odoo/http/not_found_nodb.html`
  (router.py:361): an `OdooError` cannot carry a response body; the 404 is
  rendered by the dispatcher's `handle_error`. Same for the
  `error_response` attachments of `_update_served_exception` — the errors
  are rendered once, at the door of `serve`.
- The MatchError variants without an OdooError equivalent
  (MethodNotAllowed 405, Redirect 308, WebsocketMismatch 400) surface as
  500 `OdooError::Internal` when they bubble out of serve_db (serve_nodb
  renders NotFound itself; the dispatcher's handle_error sees the
  Internal). Needs a generic HTTP-error variant in `OdooError` (docs
  decision, same bucket as `facade::abort`).
- The request body is buffered at the door of `serve` with
  `DEFAULT_MAX_CONTENT_LENGTH` (413 page over the limit); werkzeug reads it
  lazily under the dispatcher-lowered limit. The per-route lowering still
  applies to the form parsing of http-core.
- `_dispatch`'s captcha verification (ir_http.py:477, called through the
  dispatcher) and the `_post_dispatch`/`_authenticate` addon overrides are
  reached with the routing-dict convention (`rule.routing_dict()` as the
  endpoint argument) — the calling convention is owned by the base addon
  port (see For the integrator).
- `Environment::new` in `serve_db` takes `session.uid_opt().unwrap_or(0)`:
  Python allows `uid=None` on the environment; the port's uid is `i64`.
- `MODULE_NAME_RE` (`^\w{1,256}$`) compiles with unicode word chars
  disabled: the Rust unicode `\w` makes the repetition exceed the default
  compiled-size limit. Module names are ASCII.
- `odoo.evented` lives as `router::EVENTED: AtomicBool` (the module global
  of `odoo/__init__.py`; the integrator may move it to the base crate).
- Tests: the config-dependent tests serialize over a shared `CONFIG_LOCK`;
  the session test points `data_dir` at the SAME scratch directory as the
  session unit's save_session test (the global session store is built on
  first use) and leaves the directory in place.

## Tests
- routing_map/converters.rs: the default converters (regex shapes, int/float
  binding, uuid), the converter arguments (`signed`, `min`/`max`,
  `fixed_digits`, `any`), the base converters (signed int override, the
  model converters registered).
- routing_map/rules.rs: simple matching, converters binding, strict_slashes
  both modes with the redirects, methods (405 union + the OPTIONS
  append of `RoutingMap::add`), host, redirect_to filling, defaults,
  merge_slashes=false, percent-decoded paths, build_only, websocket rules,
  converter arguments.
- routing_map/tests.rs: the `route` sanitization (defaults, json alias,
  unknown-type panic, method alias, bearer/force_guest asserts, several
  paths, callable readonly), the `http_route!` macro (handler invocation,
  kwargs filtering, `Response::load` for http type, jsonrpc type, all-kwargs
  pass-through, the bearer_scope panic through `route()`), the merging rules
  (type pinned, readonly modes, inherited keys), `_generate_routing_rules`
  (module grouping, override merge, nodb_only filter, '' module, the merged
  routes matching through a real `RoutingMap`), `Controller::env`,
  `submap_routing_keys`.
- router/tests.rs: `db_filter` (%d/%h, www+port stripping, prefix match,
  invalid regex, db_name intersection, request-host fallback),
  `static_path`/`get_static_file` (resolution, authority mismatch, segment
  shapes, unknown module/missing file/traversal), `safe_join`, 
  `serve_static` (url parsing, module-not-found 404, a real file with the
  streamed length + nosniff), `set_csp`, `dispatch_rpc` (invalid service,
  the hook), the RegistryError marker, `set_session_and_dbname` (session db,
  header db, the 403 conflict, the logged-out dbfilter reject),
  `serve_nodb` (404; the dispatch pipeline test is `#[ignore]`d until the
  integrator wires the `set_csp` todo of `Dispatcher::post_dispatch`),
  the normpath/urlparse helpers, EVENTED, the error rendering of `serve`.

## Dependencies added
- None (the unit uses the crates already listed in
  `crates/core/odoo-http/Cargo.toml`; nothing was appended).

## For the integrator
- The unit scratch crate (`porting/tmp/units/http-routing/src/lib.rs`) was
  regenerated by the coordinator (http-routing now includes dispatcher.rs +
  session/mod.rs read-only — thank you); `session/mod.rs` imports
  `crate::geoip`, which the generator's http-routing `Includes` line does
  NOT carry: the scratch lib.rs carries a hand-added
  `#[path = ".../geoip.rs"] pub mod geoip;` line. Please add `'geoip'` (or
  `$httpContracts`) to the http-routing Includes in
  `porting/scripts/make_unit_crates.ps1` so a regeneration keeps the unit
  compiling.
- `u.cmd http-routing test` currently fails on ONE doctest of
  `dispatcher.rs` (line 286, unit http-dispatch): an indented rst
  `.. code-block:` that rustdoc compiles as Rust. Fence it (```text) in
  dispatcher.rs — the only thing between the unit and a fully green
  `u.cmd http-routing test`.
- `Dispatcher::post_dispatch` (dispatcher.rs:145) has a
  `todo!("uses router.root.set_csp")`: wire it to
  `crate::router::root().set_csp(response)` (the http-routing unit is
  compiled read-only in http-dispatch's unit crate, so the call is already
  available there at integration). `router::tests::test_serve_nodb_dispatch`
  is `#[ignore]`d on exactly that todo — un-ignore it after wiring.
- Replace the todos listed under "Not ported": `initialize` (module loader +
  server-wide modules), `db_list` (modules-db), the fallback response hook,
  the model-converter `to_python` (needs a sync bridge or an async
  converter), the `retrying` loop in `serve_db`, the ormcaches parent
  update (orm: expose the transaction's ormcaches).
- `serve_db` builds the per-db routing map itself (`get_db_router`) instead
  of calling `ir.http.routing_map()` (a model method cannot return a
  routing map). The maps are cached per db on the Application and never
  invalidated — wire the invalidation to the registry signaling (the
  ormcache clearing of ir_http.py) when modules install/uninstall.
- The ir.http model-method convention used by `serve_ir_http` /
  `serve_ir_http_fallback`: `_authenticate` and `_pre_dispatch` receive the
  routing dict of the route (`rule.routing_dict()`, the port of the
  endpoint/rule objects) and the path args; `_authenticate_explicit`
  receives the routing dict; `_get_host_id_from_domain` receives the host
  string. The base-ir-http unit must agree on these shapes.
- Replace the 405/308/400 gap: a generic HTTP-error variant in `OdooError`
  would also un-drop the not_found_nodb.html page and the
  `error_response` attachments (see Deviations).
- http-core leftovers that this unit answers: `Stream::new(type_: Url)`'s
  `router.root.get_static_file` todo can now be wired to
  `crate::router::root().get_static_file(...)`.
- The `Route.routing` mapping of routes built by `route()`/the merge now
  carries the standard routing keys (`routes`, `methods`, `type`, `auth`,
  `csrf`, `save_session`, `cors`, `readonly` when fixed) — the contract
  doc says "the remaining **routing"; dispatchers reading `routing['type']`
  etc. (as the Python dispatchers do) will find them.
