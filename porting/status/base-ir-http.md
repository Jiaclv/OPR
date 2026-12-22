# base-ir-http
- Crate: crates/addons/base (file `src/models/ir_http.rs` + `src/models/ir_http/` submodule dir)
- Source: odoo/addons/base/models/ir_http.py, ir_profile.py, ir_profile_query.py, res_device.py
- Status: partial (the pure/ORM-reachable logic is complete and tested; the
  remaining `todo!()`s are the Response/SQL-carrying hooks and the two
  odoo-tools gaps listed below)
- Verification: `u.cmd base-ir-http check` — zero errors, zero warnings;
  `u.cmd base-ir-http test` — 40 passed / 0 failed. Test fixtures compose
  `models::base_model_methods()` + `FieldDef::setup_attrs` +
  `magic_log_access_fields()` on `Environment::null_cursor` (the ORM tests'
  own pattern); no database needed.

## Ported
- ir_http.rs (entry): `EXTENSION_TO_WEB_MIMETYPES`, `AuthRequirements` /
  `CheckIdentityResult` (the TypedDicts as structs with `to_value()`), `IrHttp`
  (AbstractModel, all 36 methods registered in file order), the slug helpers
  `_is_valid_char` / `_slugify_one` / `_slugify` (incl. the splitext quirk) /
  `_slug` / `_unslug` as associated fns + registered wrappers, `split_ext`
  (os.path.splitext), `sort_keys` (json.dumps sort_keys=True), `sha1_hexdigest`
  (real, sha1 crate). Full ports: `_get_host_id_from_domain` (with
  `parse_host_netloc` approximating urllib3 parse_url), `_get_public_users`,
  `_auth_method_bearer` (bearer-token regex, Sec- headers, apikey check,
  stateless session), `_auth_method_user` / `_auth_method_none` /
  `_auth_method_public`, `_authenticate` (is_cors_preflight → auth='none'),
  `_authenticate_explicit` (session check + safe-context env rebuild + auth
  dispatch by name + the must_check_identity tail), `_sanitize_cookies`,
  `_pre_dispatch` (max_content_length via ICP, dispatcher pre_dispatch, lang
  fallback), `_dispatch` (captcha + SAFE_HTTP_METHODS), `_post_logout`,
  `_gc_sessions` (ODOO_SKIP_GC_SESSIONS + session vacuum),
  `_get_translations_for_webclient` (lang_params dict; per-module
  translations todo), `_get_web_translations_modules`, `_get_web_translations_lang`,
  `_get_web_translations_hash` (translation_cache + cr.cache + sha1 over
  sort_keys'd scriptsafe JSON), `_is_allowed_cookie`,
  `_verify_request_recaptcha_token` (None in base), `_must_check_identity`
  (get_device, ICP base.session_check_device, trusted bookkeeping),
  `_check_identity` (auth methods, 1FA/2FA session bookkeeping, device
  trusted). Helpers: `request_of`, `get_lang_code` (port of
  misc.get_lang:305-320 against res.lang — get_lang itself is a tools todo),
  `filter_domain`, `write_back_device`.
- ir_http/ir_profile.rs: `IrProfile` (all 16 fields, meta order/log_access),
  `BaseEnableProfilingWizard` (transient, duration/expiration), `ProfileParams`
  (the `_parse_params` dict as a struct with parse/to_value/speedscope),
  full ports of `_gc_profile` (search+unlink, done/remaining tuple),
  `_has_memory_traces`, `_get_memory_data` (baselined points),
  `_compute_config_url`, `_compute_speedscope`, `_default_profile_params`,
  `_parse_params`, `_generate_speedscope` (json.loads of the stored
  init_stack_trace/sql/traces_async, Speedscope building, tabs/temporal
  aggregation, scriptsafe dumps), `_compute_speedscope_url`, `_enabled_until`,
  `_ensure_sql_query_records`, `set_profiling` (full session flow via
  odoo_http::root::request — wizard action for system users, UserError
  otherwise), `action_view_speedscope`, `action_open_sql_queries`,
  `_compute_expiration` (RelativeDelta minutes/hours/days/months), `submit`.
  Helpers: `parse_init_stack_trace` / `parse_profile_entries` (stored JSON →
  typed CapturedFrame/ProfileEntry), `generate_speedscope_bytes`, `add_outputs`
  (the real `_add_outputs` body), `has_memory_traces`.
- ir_http/ir_profile_query.rs: `IrProfileQuery` (all 7 fields, meta
  order/rec_name/log_access), `_compute_formatted_query` (format_query),
  `action_explain_analyse`, `_explain_analyse_one` (ensure_one, is_system
  check, stacked-statement refusal, EXPLAIN (ANALYZE, COSTS, VERBOSE, BUFFERS)
  inside a savepoint whose rollback discards the writes, Sql errors →
  UserError, plan join).
- ir_http/res_device.rs: `ResDeviceLog` (all 9 fields, `_update_device` full:
  update_device + INSERT via SQL::format_named + readonly post-commit hook +
  post-rollback hook + session save; `_gc_device_log` full: the DELETE..USING
  composition with the lastcall filter and the retention clause;
  `__update_revoked` full: search_fetch batches + session_store missing
  identifiers + revoke + mid-loop commit), `ResDevice` (`_auto=false`, all 9
  stored + 6 computed fields; `_compute_is_current`, `_compute_device_info`
  via the vendored useragents parser + MOBILE_PLATFORMS, `init`
  (drop_view_if_exists + CREATE OR REPLACE VIEW), `_query` as an associated
  fn returning the exact SQL), `ResSession` (`_inherit=['res.device']`,
  `_auto=false`; `_compute_is_current`, `_compute_session_info` (via
  res.device._read_group kwargs call), `_compute_display_name`
  (capitalize), `_order_field_to_sql` (super passthrough; is_current branch
  todo), `_query`, `revoke`/`_revoke` (delete_from_identifiers, revoke
  devices, logout of the current session)).

## Not ported (todo!() in code)
- IrHttp._get_converters — the converters ARE
  odoo_http::routing_map::converters::base_converters(); converter objects
  cannot travel through Ret (ir_http.py:249)
- IrHttp._match — needs the per-db routing map, built by
  Application::get_db_router (unit http-routing) (ir_http.py:254)
- IrHttp._geoip_resolve — `Request._geoip_resolve()` does not exist on the
  ported Request yet (unit http-core; the GeoIP reader itself is
  odoo_http::geoip) (ir_http.py:425)
- IrHttp._dispatch — `endpoint(**request.params)` + qweb flatten are inlined
  in dispatcher.rs::call_endpoint (unit http-dispatch); a model method cannot
  return a Response (ir_http.py:483)
- IrHttp._post_dispatch — `request.dispatcher.post_dispatch(response)` needs
  the Response object (ir_http.py:490)
- IrHttp._handle_error — returns the rendered Response (ir_http.py:498)
- IrHttp._serve_fallback tail — `attach._to_http_stream().get_response()`:
  needs the ir.attachment stream (unit base-ir-attachment) + a response hook;
  the attachment lookup itself is ported (ir_http.py:505)
- IrHttp._redirect — werkzeug.utils.redirect is inlined in Request::redirect;
  a model method cannot return a Response (docs/HTTP_DESIGN.md §4 response
  hook) (ir_http.py:510)
- IrHttp._generate_routing_rules — the call is
  odoo_http::routing_map::generate_routing_rules(modules, false, converters);
  its (url, Route) pairs cannot travel through Ret (ir_http.py:514)
- IrHttp.routing_map — built and cached per database by
  Application::get_db_router (unit http-routing); wire the ormcache
  invalidation on module install/uninstall (ir_http.py:517)
- IrHttp._get_cached_web_translations_hash — `__cache__.get_value(...,
  cache_default='')`: the registry ormcache peek API does not exist in
  odoo-orm (ir_http.py:610)
- IrProfile._add_outputs — takes the live Speedscope builder; the registered
  form is a signature placeholder, the body is `add_outputs()` called by
  `generate_speedscope_bytes` (ir_profile.py:147)
- IrProfileQuery._compute_query_preview — `shorten` is private in
  odoo-tools' speedscope port; make it pub and delegate (ir_profile_query.py:33)
- ResSession._order_field_to_sql is_current branch — returns
  `SQL('session_identifier = %s DESC', sid[:42])`; SQL cannot cross Ret —
  needs an SQL channel for order overrides (res_device.py:324)
- ResDeviceLog._update_device readonly branch — `module.current_test`
  (rollback + immediate insert during tests) needs odoo.modules.module
  (unit modules-loading); the post-commit hook path is ported
  (res_device.py:92)

## Not ported (no slot in the model description)
- `_allow_sudo_commands = False` (ir.profile, ir.profile.query) — ModelMeta
  has no such field
- `_rec_names_search = ('ip_address', 'user_agent')` (res.device.log) —
  ModelMeta has no such field
- `_composite_idx` / `_revoked_idx` (res.device.log, `models.Index(...)`) —
  ModelDef has no table-objects slot (odoo-orm has TableObject::index but it
  is not wired into ModelDef)

## Dropped (no Rust equivalent needed)
- `RequestUID`, `ModelConverter`, `ModelsConverter`, `SignedIntConverter`,
  `LazyCompiledBuilder`, `FasterRule` — werkzeug machinery owned by odoo-http's
  routing map (converters.rs/rules.rs, unit http-routing)
- `threading.current_thread().req_ident = ('bearer', token[:8])` of
  _auth_method_bearer — the task-local request carries the identity;
  server_log::set_req_ident belongs to the server wiring
- `request.env.transaction.default_env = request.env` of _auth_method_none —
  the transaction's default env has no public setter in odoo-orm
- session_info / get_frontend_session_info — NOT part of Odoo 20's
  base/models/ir_http.py (they live in web/models/ir_http.py, unit
  web-ir-http); nothing to port here

## Deviations from the Python behaviour
- The TypedDicts become structs (`AuthRequirements`, `CheckIdentityResult`)
  with `to_value()`; absent keys behave like `dict.get` defaults.
- python-slugify is not ported: `_slugify_one` always takes the manual NFKC
  path — the behaviour of an Odoo install without python-slugify (the import
  is optional in the Python file).
- `_unslug` parses the Rust integer forms (optional sign + digits; Python's
  `int()` also accepts `_` separators and non-ASCII digits, URLs carry none).
- `_slug` carries the recordset form as the id itself (records cannot ride
  through Value); the `(id, name)` tuple form is exact.
- `_is_valid_char` writes the Python character classes out (`\p{M}`,
  `[\p{L}\p{N}_]`) because the Rust regex `\w` also matches marks and
  connector punctuation.
- `_get_host_id_from_domain`: urllib3 `parse_url` is approximated by
  `parse_host_netloc` (scheme-optional authority split, userinfo stripped,
  host lowercased, unparsable → no match). The Website lookup, the
  (sequence, id) sort and the `[:1].id` result are exact.
- `get_lang_code` is the port of misc.get_lang returning the `.code` (the
  only use in this file); the fallback env uses sudo instead of
  `with_user(SUPERUSER_ID)` (Records has no with_user).
- `_authenticate_explicit`: the rebuilt no-user env uses uid 0 (the port's
  uid is not nullable — the serve_db convention); `raise exc from cause` is
  flattened (one error type — the first expiry wins); of the
  `except (AccessDenied, HTTPException)` branch only AccessDenied passes
  through (facade::abort-raised HTTP errors cannot be told apart — the
  generic HTTP-error variant gap).
- `_auth_method_bearer`: werkzeug `Unauthorized` (401 +
  `WWWAuthenticate('bearer')`) maps onto AccessError (403) — same gap.
- `_auth_method_user`/`_auth_method_none`/`_auth_method_public`:
  `request.env.uid is None` ↔ uid 0.
- `_pre_dispatch`: the BaseModel path args are not re-bound nor access-checked
  yet — the port's converters bind plain ids (the model converters'
  to_python is unit http-routing's todo); the loop's place is marked in the
  code.
- `_dispatch`: the captcha + SAFE_HTTP_METHODS check is live; the endpoint
  call is the dispatcher's.
- `_get_web_translations_modules` returns a sorted list (Python set —
  unordered consumer).
- `set_profiling` / `_must_check_identity` / `_check_identity` mutate a copy
  of the session and write it back (Python mutates the live session object);
  mutated devices are written back by (ip_address, user_agent) match because
  odoo-http's keyed `store_device` helper is private.
- `_update_device` is called by session::check WITHOUT the request (a Request
  cannot cross Records::call) — the method reads the task-local request, as
  http-session's status file anticipated.
- `revoke` carries a comment for its `@check_identity` decorator (no
  decorator flag in MethodFlags yet).

## Dependencies added
- none by this unit: the ported code uses odoo, odoo-tools, odoo-orm,
  odoo-http, sha1, regex, unicode-normalization, chrono — all in the
  generated unit manifest. `sha1 = { workspace = true }` must be in
  crates/addons/base/Cargo.toml (add it if missing — ir_http.py:599 needs it).

## For the integrator
- The ir.http hooks read the current request through
  `odoo_http::root::request()`; router.rs `serve_ir_http` /
  `_serve_ir_http_fallback` must `request.set_endpoint(MatchedRoute)` before
  calling them (they pull the typed Route/RouteArgs from the request) and
  pass the routing dict + path args as formal arguments:
  `_authenticate(routing)`, `_pre_dispatch(routing, path_args)`,
  `_authenticate_explicit(routing)`, `_get_host_id_from_domain(host)` — the
  shapes recorded in porting/status/http-routing.md.
- The Response-returning hooks (_redirect, _serve_fallback tail, _post_dispatch,
  _handle_error, the _dispatch tail) need a response hook through the calling
  convention (docs/HTTP_DESIGN.md §4); dispatcher.rs::call_endpoint already
  inlines the `_dispatch` tail — keep the captcha check ahead of it.
- routing_map(): wire the ormcache('routing') invalidation to the registry
  signaling when modules install/uninstall (the get_db_router cache is never
  invalidated today — http-routing's status file says the same).
- Make `odoo_tools::speedscope::shorten` pub and replace
  IrProfileQuery::_compute_query_preview's todo with
  `shorten(query.as_str())`.
- Give the order overrides an SQL channel (ResSession._order_field_to_sql's
  is_current branch) or move that branch into orm-search's order handling.
- `@check_identity` on res.session.revoke: add the decorator flag
  (MethodFlags) or apply res_users.py's wrapper at the RPC layer (unit
  base-res-users).
- `Request._geoip_resolve` (requestlib.py) is missing on the ported Request —
  add it in http-core; `_geoip_resolve` then delegates.
- `_get_cached_web_translations_hash` needs an ormcache peek API
  (`get_value` with a cache_default) in odoo-orm.
- `_serve_fallback`'s tail needs `ir.attachment._to_http_stream()` (unit
  base-ir-attachment) plus the response hook.
- `code_translations.get_web_translations` (unit tools-translate) fills the
  per-module loop of `_get_translations_for_webclient` (and through it
  `_get_web_translations_hash`).
- `module.current_test` (unit modules-loading) restores the readonly-cursor
  test branch of `_update_device`.
- `Records::call` on the ormcache-decorated methods (routing_map,
  _get_host_id_from_domain, _get_web_translations_hash) panics on the ormcache
  wrapper todo of the dispatcher — same caveat as everywhere.
- Test fixtures (per file, the unit files are root modules):
  `fixture_class` composes `models::base_model_methods()` + `setup_attrs` +
  `magic_log_access_fields()`; `Environment::null_cursor` for the env
  (`Environment::detached` carries a closed cursor and the integrated
  field access needs a working one); hand-built `res.users`/`ir.default`/
  `ir.access` companions where the flow reaches them.


## Integration pass (base-integration)
Integration pass: `_get_cached_web_translations_hash` uses the ormcache peek API (`OrmCache::get_value(.., cache_default)`); `_auth_method_none` and the expired-session branch use `Environment::without_user` + `Transaction::set_default_env`.
