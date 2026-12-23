# web-ctl-database
- Crate: odoo_addon_web (`crates/addons/web`)
- Source: odoo/addons/web/controllers/database.py, odoo/addons/web/controllers/json.py
- Status: partial (both files ported; the gaps are the `todo!()`s listed
  below — the qweb rendering, the `odoo.modules.db` operations, the
  `get_action_triples` helper of another unit, `date.today()` and the
  `--db-filter` regex branch)

## Ported
- database.rs: `DB_NAME_RE` + `db_name_re_fullmatch` (the regex crate is not
  a dependency of this unit; the fixed pattern is matched by hand, tests
  cover it), `list_db_incompatible` (full port over `odoo::sql_db` and
  `odoo_tools::sql::table_exists`), `list_countries` (+ `parse_countries`
  and `record_field_text` over `odoo_tools::xml_utils`, testable without the
  source tree), `scan_languages` (+ `csv_rows`, a port of
  `csv.reader(delimiter=',', quotechar='"')`), `_render_template` (the whole
  context built: manage/insecure/list_db/langs/countries/pattern/databases/
  incompatible_databases, incl. the AccessDenied fallback to `request.db`;
  the three template files are read from the `web` static files; the render
  call is a todo), `_render_exception` (http_status, the `rpartition('/')`
  verb, the "Could not ... database." message), `verify_access` (full port,
  incl. the promotion of the provided master_pwd when the stored password is
  still 'admin' and `config.save(['admin_passwd'])`), the handlers
  `selector`/`manager`/`create`/`duplicate`/`drop`/`rename`/`backup`/
  `restore`/`change_password`/`list` (parameter binding with Python's
  TypeError/KeyError semantics, DB_NAME_RE validation with the 422 message,
  `str2bool` conversions), `defs()` with the 12 routes of both files in
  Python order. Also ported locally (duplicates of other units, see For the
  integrator): `verify_db_management_enabled`, `verify_admin_password`,
  `list_dbs` (modules/db.py), `db_filter`, `db_list` (router.py, minus the
  dbfilter regex branch), `current_host`, `re_escape` (Python 3.7+).
- database/json.rs: the `WebJsonController` handlers `web_json`
  (307 redirect to /json/1/...) and `web_json_1` (the whole body: the
  has_group('base.group_allow_export') check, view resolution via
  `get_view_id_and_type`, `get_view`/`_get_fields_spec`, the form
  `web_read` branch, action/user domains through `safe_eval`/`const_eval`,
  `get_default_domain`, limit/offset parsing, the calendar/gantt/cohort
  date domain, the activity-view fields, groupby/aggregates, the
  `check_redirect` canonicalization, `web_read_group` (with the
  `__extra_domain` deletion) / `web_search_read`), `_check_json_route_active`
  (base.module_base demo flag or ir.config_parameter web.json.enabled),
  `_get_action` (readonly-cursor run() of server actions with the
  ReadOnlySqlTransaction handling, `action.new(...)`, the eval context with
  allowed_company_ids, the `context.update(safe_eval(action.context, ...))`
  merge), `get_view_id_and_type`, `get_default_domain`, `get_date_domain`
  (full port: the explicit bounds and the `date.today() +
  relativedelta(day=1)` / `+ relativedelta(months=1)` default bounds over
  `odoo_tools::date_utils::RelativeDelta` and `chrono::Local::now()
  .date_naive()` — the local date, like Python's `date.today()`),
  `get_groupby` (all full ports), and the stdlib ports the file leans on:
  `url_quote`/`url_quote_plus`/`url_encode` (`urllib.parse.quote`,
  `quote_plus`, `urlencode` — checked against the stdlib), `py_int`,
  `py_join_comma`, `regex_sub_uid` (the fixed `re.sub(r'\buid\b', ...)`) and
  `re_escape` (in database.rs). `json::defs()` carries the two /json routes
  (`bearer_scope='rpc'` in `routing`).
- 20 `#[test]`s next to the code, no database needed: DB_NAME_RE,
  parse_countries (records/comments/sorting/single-quoted attributes),
  scan_languages (a temp addons path, sorting, the en_US fallback, the
  missing-column ValueError, the file_open error), verify_access (bad/empty
  password, the default-admin promotion, --no-database-list), list_dbs /
  db_list (the --database shortcut without a server, the non-deduplicating
  `sorted(config['db_name'])`, the AccessDenied propagation), db_filter
  (the `--db-filter` regex branch over the `regex` crate: re.match
  start-anchoring, the ^...$ patterns, the `%h`/`%d` replacement with the
  escaped stripped host / first domain label, the request-host default,
  re.compile errors; the --database shortcut cases), the routes
  of defs() against the Python decorators (paths, methods, types, auth,
  csrf, readonly defaults, restore's max_content_length, web_json_1's
  bearer_scope), the argument-binding errors (TypeError/KeyError), the csv
  reader shapes, re_escape, get_date_domain (explicit bounds, the missing
  date_start ValueError, and the default bounds compared against the same
  RelativeDelta computation with the first-of-consecutive-months
  invariants), get_groupby (query params, falsy strings, pivot
  row/col/normal/measure extraction with invisible fields, kanban
  default_group_by incl. the empty-attribute case, missing field names
  kept as None with the join TypeError), regex_sub_uid (word boundaries),
  py_int (str/bool/float/ValueError/TypeError) and the url encoding
  (stdlib-probed values).

## Not ported (todo!() in code)
- database.py:124 `_render_template` — renders a qweb template
  (the ir.qweb engine of the base addon does not exist yet); the whole
  context is built first and the three `database_manager*.qweb.html`
  templates are read.
- database.py:167/196/212/228/246/275 — `odoo.modules.db.create` /
  `.duplicate` / `.drop` / `.rename` / `.dump` / `.restore` (unit modules-db;
  a Rust port exists in `crates/core/odoo-modules/src/db.rs` but odoo-modules
  is not a dependency of this unit crate). The surrounding code (the
  argument evaluation, the temp-file dance of backup/restore, the session
  bookkeeping of create/drop, the redirects) is described in comments at the
  call sites; the handlers compute every argument before the todo.
- database.py:308 `db_list()` inside `_render_template` and
  `Database.list` — ported locally (see above), reachable as is; the
  canonical implementation belongs to unit http-routing.
- json.py:210 `get_action_triples` (unit web-ctl-session) —
  `WebJsonController._get_action` calls it as its first step; everything
  around it is ported (the readonly-cursor `run()`, the
  ReadOnlySqlTransaction → AccessError handling, `action.new`, the eval
  context, the context merge), so it becomes reachable as soon as
  controllers/utils.py lands.

## Dropped (no Rust equivalent needed)
- The `from odoo.http import ...` / `import odoo.*` machinery, the
  `logging.getLogger(__name__)` object (→ `odoo::logging::Logger::new`
  with the Python logger name; `log::` macros are unavailable in this unit
  crate's dependency list).
- Python keyword-only defaults (`backup_format='zip'`, `filestore=True`,
  `copy=False`, ...) — Rust callers read them from the kwargs with the same
  defaults, as the Python dispatcher does.
- The `typing` imports, `from collections.abc import Iterable`,
  `from operator import itemgetter` (→ closures/slices).

## Deviations from the Python behaviour
- The `@route` attributes are encoded per the `Route` contract:
  `csrf=None` where the Python decorator does not set it (the default is
  per route type: enforced for 'http', disabled for 'jsonrpc'),
  `methods=&[]` for the routes without `methods` (all methods allowed), and
  `readonly=Fixed(true)` everywhere — the default of the decorator is
  `auth == 'none'` (`_check_and_complete_route_definition`), and every route
  of these two files is auth='none' except the two /json routes, which set
  `readonly=True` explicitly.
- The handlers cannot attach a rendered error page to a raised exception
  (Python: `e.error_response = _render_exception(e); raise` and
  `raise UnprocessableEntity(response=res)`): the port's `OdooError` has no
  response field, so the handlers return the error and the dispatcher
  renders it. The naming-issue error keeps its message and 422 status
  (UserError); `_render_exception` is ported and public for the integrator
  to wire once errors can carry responses.
- `UnprocessableEntity` (422) → `OdooError::user`; `BadRequest` (400) has no
  variant in the port's error taxonomy — the BadRequest raises of json.py
  (missing record id, invalid view type, bad limit/offset literals) surface
  as user errors (422) with the Python messages.
- `_render_exception`'s `getattr(exception, 'http_status', 422)` — every
  `OdooError` has an http_status; the port's `Internal` variant maps to 500
  where non-HTTP Python exceptions would default to 422.
- The regex-based pieces with fixed patterns are hand-matched:
  `DB_NAME_RE.fullmatch`, `re.escape`, `re.sub(r'\buid\b', ...)`. The
  user-provided `--db-filter` pattern goes through the `regex` crate; its
  `re.match` anchoring is reproduced by keeping only the matches whose
  start is position 0 (`Regex::find(db).start() == 0`), which is exactly
  Python's "zero or more characters at the beginning of string" semantics
  (no end anchoring, empty matches at position 0 included). A malformed
  dbfilter raises `re.error` in Python and an `OdooError::internal` here.
- `_get_action`: the Python passes `action` explicitly to
  `action._get_eval_context(action)`; through the port's calling convention
  the receiver already is the record, so the call passes no positional
  argument (the ported `_get_eval_context` of the base addon must read the
  receiver, not a parameter). `action.has_field_access(field, 'read')`
  receives the field NAME instead of the Field object. `action.new(...)`
  loses the `ref=` kwarg (none is used here).
- `date.fromisoformat` → `odoo::value::parse_date`, which also accepts full
  ISO datetime strings (looser than Python's strict `date.fromisoformat`).
- `filters_from_context` is split in two passes so the XML tree (an sxd
  document, not Send) never lives across an await point: the Python's
  generator validates/evaluates lazily per key, the port validates all
  `search_default_*` names first, fetches the search view once, then
  collects the filter domains. When a first filter both has a domain whose
  safe_eval fails AND a later key has an invalid name, the Python reports
  the safe_eval error and the port the name error; the success path is
  identical. The same reordering applies to the date-domain/groupby
  computation of `web_json_1` (computed from the tree in one block before
  the activity-field awaits; the spec/kwargs mutations stay in the Python's
  order).
- `scan_languages`, `list_countries` and `verify_access` are sync, like
  their Python originals (file I/O and config access only).
- `Database.list` returns the raw result as a JSON body; the JSON-RPC
  envelope is the JsonRPCDispatcher's job (unit http-dispatch) — the
  handler contract only produces a `Response`.
- `list_db_incompatible` closes the cursor for compatible databases too
  (Python's `with` block); the `cr._cnx.close()` of incompatible ones is the
  same close, the comment kept.
- `config.root_path()` (the base crate) is the directory of the running
  binary, not the Python `odoo` package directory: `list_countries` reads
  `<root_path>/addons/base/data/res_country_data.xml` exactly like the
  Python, which only resolves once the integrator's runtime points
  root_path/addons_path at the source tree (the config.rs doc comment
  documents this base-crate deviation).

## Dependencies added
- none by this unit's code beyond what the integrator committed:
  `chrono = { workspace = true }` and `regex = { workspace = true }` (plus
  `unicode-normalization`, added by another web unit) now live in
  `crates/addons/web/Cargo.toml`. NOTE: the unit scratch manifest
  (`porting/tmp/units/web-ctl-database/Cargo.toml`, generated, not
  committed) was NOT regenerated after that commit, and scratch crates
  cannot name transitive dependencies — the three dependency lines the
  generator would produce were added to the scratch manifest by hand
  (verbatim workspace specs). A later regeneration reproduces them.
- tokio is NOT in the unit crate's dependency list, so the async tests use
  a minimal `block_on` and `odoo::logging::Logger` replaces the `log`
  macros.

## For the integrator
- Replace the local duplicates with the canonical ports once the crates are
  wired: `verify_db_management_enabled` / `verify_admin_password` /
  `list_dbs` → `odoo_modules::db` (crates/core/odoo-modules/src/db.rs);
  `db_list` / `db_filter` → `odoo_http::router` (unit http-routing) — the
  dbfilter matching of this port (regex crate, re.match anchoring via
  `find(db).start() == 0`) is the reference behaviour for that port.
- Regenerate the unit scratch manifests (or re-run the generator when
  allowed) so `porting/tmp/units/*/Cargo.toml` picks up the new
  chrono/regex/unicode-normalization dependency lines by themselves; the
  hand-added lines in this unit's scratch manifest mirror the generator's
  output exactly.
- Replace the six `odoo.modules.db.*` todos (database.py:167/196/212/228/
  246/275) with calls into odoo-modules' `create`/`duplicate`/`drop`/
  `rename`/`dump`/`restore`, then re-add the session bookkeeping
  (`authenticate`/`save_session`/`logout` — unit http-session), the
  tempfile/send_file plumbing of backup/restore, and the redirects.
- Replace the qweb todo in `_render_template` with the ir.qweb engine's
  `render('database_manager', d, load)` once base's ir_qweb exists (the
  template sources are already read; the Python `load` closure picks
  `html.document_fromstring` for 'database_manager' and
  `html.fragment_fromstring` for the two partials).
- Replace the `get_action_triples` todo (json.rs) with
  `controllers/utils.py::get_action_triples(request.env, subpath,
  start_pos=1)` (unit web-ctl-session), wrapping `ValueError` into the
  BadRequest-shaped error like the Python generator does.
- Give `get_date_domain` a `date.today()` once chrono is reachable from
  this crate (todo at json.py:302).
- If `OdooError` grows a way to carry a rendered response, wire
  `render_exception` back into the `except` blocks of create/duplicate/
  drop/rename/backup/restore/change_password and attach the rendered page
  to the 422 naming-issue errors (the functions are ported and public).
- The `_get_eval_context` / `has_field_access` calling-convention notes in
  Deviations must be reconciled with the base addon's ported signatures.
- controllers.rs (integrator-owned) already declares `pub mod database;`
  and calls `database::defs()`; `database.rs` declares
  `#[path = "database/json.rs"] pub mod json;` (an explicit path attribute
  is required because the unit scratch crate includes database.rs through a
  `#[path]`, which changes the child-module lookup).

## Integration pass (2026-12-23)
- The local duplicates delegate to the canonical ports: `verify_db_management_enabled`
  / `verify_admin_password` / `list_dbs` → `odoo_modules::db`, `db_filter` →
  `odoo_http::router::db_filter` (the local `db_list` composition stays —
  the odoo-http `db_list` still lacks its `list_dbs` wire; the `re_escape` /
  `current_host` copies are gone with their tests).
- `create`/`duplicate`/`drop`/`rename`/`backup`/`restore` call
  `odoo_modules::db::*` with the full Python bookkeeping (session login of
  create, the unusable-cursor closes, the drop logout, the in-memory dump +
  `odoo_tools::send_file` attachment, the named-temp-file restore).
- `json.rs` `_get_action` reaches `session::utils::get_action_triples`.
- `_render_template` keeps its `todo!`: the database-less qweb render is
  still a `todo!` in the base crate (`ir_qweb_render/ir_qweb.rs`, the mock
  engine needs the ir.qweb methods composed) — see `web-integration.md`.
