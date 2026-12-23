# web-ctl-session
- Crate: odoo_addon_web (`crates/addons/web`, file `src/controllers/session.rs`
  + submodule directory `src/controllers/session/`)
- Source: odoo/addons/web/controllers/utils.py, session.py, home.py, webmanifest.py
- Status: partial (every symbol ported or `todo!()`ed; the gaps are listed below —
  QWeb rendering, the babel PO parser, `modules.Manifest.for_addon`,
  `mimetypes.guess_type`, and the `Records` methods the unit's ORM shim does
  not carry)

## Ported
- session.rs (aggregator): the `http_handler!` wiring, `pub fn defs() ->
  Vec<Route>` (all 28 routes of the three controller files, in file and
  declaration order), the shared helpers (`ret_value`, `ret_object`,
  `ret_records`, `jsonrpc_result`, `required_kw`/`required_string`,
  `make_response_with_headers`/`make_json_response_with_headers`, the
  `render_template` seam) and the `Records` seams for the methods missing
  from the unit's ORM shim.
- session/utils.rs: `og_title_from_path`, `clean_action` (+ the
  `clean_action_fields` comprehension factored out for tests), `ensure_db`,
  `generate_views`, `get_action`, `get_action_triples`,
  `_get_login_redirect_url`, `is_user_internal`, `_local_web_translations`,
  `JAVASCRIPT_TRANSLATION_COMMENT`, the URL helpers
  (`urlsplit_path`, `urlsplit_hostname`, `iri_to_uri`, `unquote`,
  `unquote_plus`, `decode_query`, `url_split_query`, `is_digit`, `base_url`,
  `full_url`) and the local stand-ins of `router.db_filter` / `router.db_list`
  / `modules.db.list_dbs` (the unit shim has no `router` module).
- session/session.rs: the ten routes of `session.py` — `get_session_info`,
  `authenticate`, `modules`, `check`, `account`, `destroy`, `logout`,
  `session_identity`, `session_identity_check`, `session_fingerprint_check` —
  with the `odoo_http::session` calls (`touch`, `authenticate`, `save_session`,
  `logout`, `update_device_fingerprint`) and the dynamic model calls
  (`ir.http.session_info`, `ir.http._check_identity`,
  `ir.config_parameter.get_str`).
- session/home.rs: the `Home` controller — the constants
  (`SIGN_UP_REQUEST_PARAMS`, `LOGIN_SUCCESSFUL_PARAMS`, `CREDENTIAL_PARAMS`),
  `index`, `web_client` (four paths, `Readonly::Dynamic(_web_client_readonly)`),
  `web_load_menus`, `_login_redirect`, `web_login` (hybrid auth=public/user
  simulation, credential filtering, the `AccessDenied` message distinction via
  `e.args() == AccessDenied().args()`, the opengraph values), 
  `login_successful_external_user`, `switch_to_admin`
  (`invalidate_ormcache("default")` + `update_session_token`), `cloc_report`
  (`Cloc::count_env` + `report_as_dict`), `health` (the
  `db_connect(db_system)` probe), `robots`, `_get_allowed_robots_routes`.
- session/webmanifest.rs: the `WebManifest` controller — `_get_shortcuts`
  (the `module_names.index` sort of the search result), `_get_webmanifest`,
  `webmanifest`, `service_worker`, `_get_service_worker_content`, `_icon_path`,
  `offline`, `scoped_app`, `scoped_app_icon_png` (the `image_process` PNG
  generation), `scoped_app_manifest`, `_get_scoped_app_shortcuts`,
  `_get_scoped_app_name`, `_get_scoped_app_icons`, `_has_share_target`.

## Not ported (todo!() in code)
- `request.render` for the QWeb templates — `web.check_identity`
  (session.py:95), `web.webclient_bootstrap` (home.py:80),
  `web.login` (home.py:171), `web.login_successful` (home.py:181),
  `web.webclient_offline` (webmanifest.py:113), `web.webclient_scoped_app`
  (webmanifest.py:133). The `render_template` seam of the aggregator is the
  `todo!` (`Request::render`'s future is not `Send` in http-core, and the
  ir.qweb engine does not exist); the routes, the parameter handling, the
  context building and the redirects around them are ported in full.
- `_local_web_translations` — utils.py:276 uses
  `babel.messages.pofile.read_po` (third-party babel; no PO parser in the
  Rust dependencies).
- `guess_type` — webmanifest.py:37 and :200 use `mimetypes.guess_type`
  (needs the `mime_guess` crate, in `[workspace.dependencies]` but not in the
  `web` addon crate's dependency list).
- `_get_scoped_app_name` — webmanifest.py:186 uses
  `modules.Manifest.for_addon` (unit modules-graph).
- `scoped_app_icon_png` svg branch — webmanifest.py:143 uses
  `modules.Manifest.for_addon` (unit modules-graph).
- `Records.search` — utils.py:187, utils.py:196, webmanifest.py:18,
  webmanifest.py:23 (unit orm-search; via the `records_search` seam of the
  aggregator).
- `Records.exists` — utils.py:177 (unit orm-search; via `records_exists`).
- `Records.filtered` — webmanifest.py:28 (unit orm-read; via
  `records_filtered`).
- `Records.mapped` — webmanifest.py:32 (unit orm-read; via `records_mapped`).

## Dropped (no Rust equivalent needed)
- `_lt = LazyTranslate(__name__)` (home.py:25) — translations are English
  source strings; `list_as_website_content=_lt("Login")` becomes the plain
  string `"Login"` in the route's `routing`.
- The unreachable `if not parts: raise ValueError(...)` branch of
  `get_action_triples` (behind `while parts:`).
- `_web_client_readonly`'s `self` — a plain `fn(&Route, &RouteArgs) -> bool`.

## Deviations from the Python behaviour
- `ensure_db` cannot abort the request with a redirect response (the port's
  `OdooError` carries no `Response`), so it returns
  `OdooResult<Option<Response>>`: `Ok(Some(response))` where Python raised
  `abort(request.redirect(...))`, `Ok(None)` to continue. The in-crate callers
  (`index`, `web_client`, `web_login`) return the response.
- `Session.authenticate`: Python builds `odoo.api.Environment(cr, None, {})`
  (a `None` uid); the port's environments take an integer uid, the stand-in is
  `SUPERUSER_ID` with `su=false` (the model-level `authenticate` call and the
  `with_user` of `session_info` override the user explicitly).
- `web_login`'s `if request.env.uid is None:` is approximated with
  `request.session().uid().is_null()` — the env of an auth='none' route is
  built from the session, so its "no user" state matches the session's.
- `og_title_from_path` catches the `ValueError` (debug log) and any other
  exception (warning log) separately in Python; the port's taxonomy has one
  internal kind for both, so everything takes the warning branch.
- `_get_login_redirect_url` returns `url.to_string()` where Python returns the
  possibly-`None` `_mfa_url()` result (`str(None)` is `"None"`).
- `/web/session/modules` returns `list(request.env.registry._init_modules)` —
  Python's set order is arbitrary; the port's `BTreeSet` iterates sorted.
- The port's `request.session()` hands out clones; every mutation
  (`request.session.db = db`, `touch`, `logout`, ...) is written back with
  `set_session` (and `set_session_id` when the session is replaced in
  `ensure_db`).
- `/web/health` serializes with the port's `json_dumps` (`ensure_ascii=False`)
  where Python uses `json.dumps` (`ensure_ascii=True`) — the payload is ASCII.
- The `urljoin` failure of the `og_url` fallback catches any
  `OdooError`, Python only `ValueError`.
- `is_digit` accepts the ASCII digits only (`str.isdigit` also matches
  unicode digits — the routing paths do not carry them).
- `urlsplit_path`, `urlsplit_hostname`, `iri_to_uri`, `decode_query`,
  `url_split_query`, `unquote` are hand-ported stand-ins for
  `urllib.parse` / werkzeug (the fragment splits before the query; the
  hostname drops userinfo/port and lowercases; `iri_to_uri` keeps existing
  `%XX` escapes and percent-encodes every other byte; `decode_query` keeps
  blank values and the first value of a repeated key).
- `get_action_triples` collects the Python generator into
  `Vec<(Value, Records, Value)>` (`null` stands for the `None` ids) — that is
  also the shape the database/json unit stubbed for.
- `Router.db_filter` / `db_list` / `modules.db.list_dbs` are ported locally
  (the same code as controllers/database.rs) because the unit's odoo-http shim
  does not include the `router` module.
- `Cloc.count_env(&Value)` takes a placeholder environment value (the
  odoo-tools signature); the port passes `null` and a comment marks it — the
  call panics inside odoo-tools until that unit lands.

## Dependencies added
- None (everything comes from the crate's existing list; `mime_guess` would
  be needed for `mimetypes.guess_type`, see above).

## For the integrator
- Public helpers for the other web controller units (all reachable as
  `crate::controllers::session::<name>` after re-export, or
  `crate::controllers::session::utils::<name>`; in the unit crate they are
  `session::<name>` / `session::utils::<name>`):
  - `clean_action` — utils.rs:396:
    `pub async fn clean_action(action: &mut Object, env: &Environment) -> OdooResult<Object>`.
    The dataset call sites (dataset.rs:133, action.rs:122/137/216) hold a
    `Value`: `let mut obj = value.as_object().cloned().ok_or_else(...)?; let
    cleaned = clean_action(&mut obj, &env).await?;` and return
    `Value::Object(cleaned)` (the Python setdefault mutates the caller's dict).
  - `_local_web_translations` — utils.rs:851:
    `pub fn _local_web_translations(trans_file: &str) -> OdooResult<Option<Vec<Object>>>`
    (webclient.rs:190; the body is a `todo!` for the babel PO parser).
  - `get_action_triples` — utils.rs:737:
    `pub async fn get_action_triples(env: &Environment, path: &str, start_pos: i64) -> OdooResult<Vec<(Value, Records, Value)>>`
    (database/json.rs:424; that stub used `start_pos=1`, Python default 0).
  - `generate_views` — utils.rs:599: `pub fn generate_views(action: &mut
    Object) -> OdooResult<()>`; `get_action` — utils.rs:647:
    `pub async fn get_action(env: &Environment, path_part: &str) ->
    OdooResult<Records>`; `og_title_from_path` — utils.rs:357; `ensure_db` —
    utils.rs:494 (`Ok(Some(response))` = the Python abort, see Deviations);
    `is_user_internal` — utils.rs:831; `_get_login_redirect_url` —
    utils.rs:793.
- Replace the `Records` seams of the aggregator once the ORM units land:
  `records_search` → `recs.search(&domain, offset, limit, order)`
  (unit orm-search), `records_exists` → `recs.exists()` (orm-search),
  `records_filtered` → `recs.filtered(closure)` (orm-read),
  `records_mapped` → `recs.mapped(field)` (orm-read).
- Replace the local `db_filter` / `db_list` / `list_dbs` / `re_escape` /
  `current_host` of utils.rs with `odoo_http::router::{db_filter, db_list}`
  and `odoo.modules.db::list_dbs` once the router unit is a dependency (the
  same stand-ins exist in controllers/database.rs).
- Replace the `render_template` seam with `req.render(template, qcontext,
  true).await` once http-core's render is `Send` and ir.qweb exists.
- `web_client` reads `database.secret` for the `browser_cache_key` HMAC
  inline (`ir.config_parameter.get_param`) — when odoo-tools'
  `hmac_secret_from_env` is implemented, `misc_hmac_secret` (home.rs:63) can
  delegate to it.
- `Cloc.count_env(&Value)` / `hmac_secret_from_env` are `todo!()`s of
  odoo-tools (units tools/cloc, tools-a); the call sites are faithful.
- If `mime_guess = { workspace = true }` is added to
  `crates/addons/web/Cargo.toml`, implement `guess_type` in
  session/webmanifest.rs as `mime_guess::from_path(filename)
  .first_raw().unwrap_or_default().to_string()`.

## Integration pass (2026-12-23)
- The `Records` seams (`records_search` / `records_exists` /
  `records_filtered` / `records_mapped`) are the real odoo-orm methods now.
- `render_template` renders eagerly through `ir.ui.view._render_template`
  (the pipeline Python's lazy response runs in `flatten()`); the dataset
  aggregator delegates to the same helper, and the json controller reaches
  `get_action_triples` / `clean_action` from here.
- `guess_type` is `mime_guess`; the scoped-app name/icon use
  `odoo_modules::module::manifest_for_addon`.
- The local `db_filter`/`list_dbs` stand-ins now delegate to
  `odoo_http::router` / `odoo_modules::db` (the `db_list` composition
  stays — the odoo-http one is still a `todo!` there).
- Still `todo!`: `_local_web_translations`' PO parser (babel) — see
  `web-integration.md`.
