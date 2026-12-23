# web-integration
- Crate: odoo_addon_web (the whole `crates/addons/web/**`)
- Source: every unit of `odoo/addons/web` (8 porting units: web-base-1,
  web-base-2, web-extensions, web-ir-http, web-ctl-binary, web-ctl-database,
  web-ctl-dataset, web-ctl-session)
- Status: complete — the crate is one coherent compiling, tested unit; the
  remaining `todo!()`s are documented gaps with their owning crates.

## Integration pass (what was connected)
- Module tree: `lib.rs` declares `pub mod models;` / `pub mod controllers;`
  (the public-API convention of the base integration; this silenced the
  unused-`pub use` warnings of the session aggregator).
- The base-1 / base-2 seams of `models.py` are closed, all through the method
  chain (`Records::call`):
  - `web_save_offline` calls `onchange` (models.py:279, base/read.rs);
  - `formatted_read_group` / `formatted_read_grouping_sets` call
    `_web_read_group_format` (models.py:1197/1078, base/group.rs);
  - `read_progress_bar` (models.py:1676) and `_search_panel_domain_image`
    (models.py:1771, with `read_group_expand=True` and the `limit` kwarg) call
    `formatted_read_group`;
  - the production `web_read` resolver of `RecordSnapshot::diff`
    (models.py:2584/2622) is `record.call("web_read", ..)` taking the first
    row (the test stub installation still wins when present).
- `_web_read_group_fill_temporal` week granularity: `days_offset` is computed
  from `shared::lang_week_start` (models.py:1350 — the `res.lang` resolution
  the unit awaited); the tz-aware branch stays a `todo!` (below).
- ir.http: `_pre_dispatch` and `_post_logout` are implemented —
  `cx.call_super` + `_handle_debug` / `request.future_response().set_cookie
  ("cids", max_age=0)` (odoo-http grew the `FutureResponse::set_cookie`); the
  three classmethod registrations gained `.model()`, matching the base addon.
  `_sanitize_cookies` calls super and keeps its `todo!` (cookies are a
  read-only `OnceLock` cache in odoo-http, no write-back — http-core skips the
  hook).
- Controllers:
  - `render_template` (session.rs) renders eagerly through
    `ir.ui.view._render_template` — the pipeline Python's lazy `Response`
    runs in `flatten()` (base `_dispatch`); `Response::render`'s future is
    still not `Send`, so the eager render is the documented port shape. The
    dataset aggregator delegates to the same helper.
  - `service_call_kw` → `odoo_service::model::call_kw(&env.model(name), ..)`;
    `utils.clean_action` wired at its four call sites (dataset.py:40,
    action.py:47/49/57) returning the cleaned dict.
  - `json.py` `_get_action` reaches `session::utils::get_action_triples`
    (start_pos=1).
  - `bootstrap_addon_translations` (webclient.py:40): `Manifest.for_addon` →
    `odoo_modules::module::manifest_for_addon`, the `bootstrap`/`icon`/`name`
    manifest reads, `file_path(f'{addon}/i18n/{lang}.po')` and the
    `_local_web_translations` call (whose body stays a `todo!` — PO parser).
  - `_get_scoped_app_name` / the svg branch of `scoped_app_icon_png` use
    `manifest_for_addon(.., display_warning=false)` (webmanifest.py:143/186).
  - `guess_type` is `mime_guess` (webmanifest.py:37/200).
  - `digest_term` is `sha2` (webclient.py:128), with the documented sha256
    test vectors.
  - `vcard` multi-partner branch zips the vCards with the `zip` crate
    (vcard.py:25 — ZIP_STORED, the `ZipFile(buffer, 'w')` default; the port
    carries the archive length in Content-Length where Python carries the
    length of the last vCard).
  - `report_download`: `print_report_name` evaluates through
    `odoo_orm::record_snapshot::eval_with_records` (report.py:146, the
    `{'object': obj, 'time': time}` context), and the `except` branch builds
    the `serialize_exception` payload and answers the 500 directly (report.py:
    152 — an `OdooError` cannot carry a response body, the same deviation as
    the database manager's `_render_exception`).
  - `handle_export_exception` (export.py:546) uses
    `odoo_http::dispatcher::serialize_exception`.
  - `profiling`'s `url_root` is built from `httprequest().host()` with the
    `http` scheme (the convention of `odoo_http::session::authenticate`).
  - `export_xlsx` (pivot.py) writes the workbook with `rust_xlsxwriter` — the
    col-group-header carry queue, the measure headers, the `set_column(16)`
    and the data rows are ported step by step; the response carries the xlsx
    content type and the `clean_filename` disposition.
  - `ExportXlsxWriter::close` (export.py:222) serializes the recorded
    `XlsxContent` with `rust_xlsxwriter` (the nine formats of the Python
    `__init__` map to [`XlsxFormats`]; `constant_memory` has no equivalent —
    the cells are written in memory). Tested: the output is a zip container.
- The local stand-ins of web-ctl-database / web-ctl-session now delegate to
  the canonical ports: `verify_db_management_enabled` /
  `verify_admin_password` / `list_dbs` → `odoo_modules::db`, `db_filter` →
  `odoo_http::router::db_filter` (the local `db_list` composition stays —
  `odoo_http::router::db_list` still needs its own `list_dbs` wire; the
  `re_escape`/`current_host` copies and their tests are gone). Note: the
  odoo-http `db_filter` treats a configured-but-empty `--db-filter` as a
  filter, where Python's falsy `''` skips the filtering (an odoo-http
  deviation, not a web one).
- `Database.create/duplicate/drop/rename/backup/restore` call
  `odoo_modules::db::{create, duplicate, drop, rename, dump, restore}` with
  the full Python bookkeeping around them: the session login of `create`
  (`Registry::get_or_new` cursor, `Environment::new(.., SUPERUSER_ID, .., su=
  false, ..)` — the `Environment(cr, None, {})` stand-in, `session.authenticate`,
  `save_session`, `session.db = name`), the unusable-cursor closes of
  duplicate/rename, the `logout` of drop, the in-memory dump + `send_file`
  attachment of backup (the `tempfile.TemporaryFile` of Python becomes the
  dump writer's buffer; `send_file` is `odoo_tools::send_file` with the
  conditional-request headers of the port) and the named-temp-file restore
  (the uploaded `backup_file` object's `data` bytes; the file deletes on
  drop, like the Python `finally: os.unlink`).
- Dependencies added to `crates/addons/web/Cargo.toml` (all workspace except
  the last): `odoo-modules`, `odoo-service` (path), `image` (the logo
  histogram), `tempfile` (the restore dump file), `http` (the dynamic header
  names of the backup response), `zip`/`sha2`/`mime_guess` were already
  there and are used now, and `rust_xlsxwriter = { version = "0.107",
  features = ["chrono"] }` — not in `[workspace.dependencies]`, added with an
  explicit version per the porting rules (the Python `xlsxwriter`).
- The `image` histogram of `extract_image_primary_secondary_colors`
  (base_document_layout.py:204) is built: the decoded image of
  `ImageProcess::new` (private field — the decode + EXIF-orientation fix are
  repeated with the pub `binary_to_image` / `image_fix_orientation`),
  `ceil(50 * w / h)` NEAREST resize to RGBA, the color histogram (deterministic
  BTreeMap order where Pillow's `getcolors` order is unspecified), then the
  existing `primary_secondary_from_colors`.
- `_default_company_details` uses the base crate's `nl2br_enclose`
  (base_document_layout.py:36).
- `_render_template` (database manager) keeps its `todo!` — see below; the
  whole context and the three template files are built/read like the Python.

## Not ported (todo!() still in code — 20 markers, by owner)
- odoo-http (lower crate):
  - `_sanitize_cookies` body (web/models/ir_http.py:29) — the parsed cookies
    of the request are a read-only `OnceLock` cache with no write-back;
    http-core skips the hook. The `cids` normalization itself is
    `sanitize_cids()`, tested.
  - `upload_attachment`'s `httprequest.files.getlist('ufile')`
    (controllers/binary.py:222) — `get_http_params` keeps one value per key,
    so the multi-file `getlist` semantics are unreachable.
- odoo-orm (lower crate):
  - `web_unlink`'s final raise (models.py:363-375) — the `UnlinkBlockedError`
    carries a `.context` dict (`archivable`, `model_name`, `res_model`,
    `res_ids`, `blocked_ids`) read by the web client's dialog; `OdooError`
    has no context slot (only `RedirectWarning` has `additional_context`).
    The whole pin-pointing logic is ported; only the raise-with-context is
    the gap.
  - `company_logo`'s `res_id IN subselect(SQL('company_id'))`
    (controllers/binary.py:274) — `Records::_as_query` and `Query::subselect`
    exist, but the resulting SQL cannot travel as a domain-leaf `Value` in
    `search_fetch` (the domain convention carries queries as tokens, not
    SQL): the leaf needs an SQL token.
- odoo / base addon (lower crate):
  - the database-manager `_render_template` (controllers/database.py:124) —
    the database-less qweb render (`base.models.ir_qweb.render`, the
    `MockIrQWeb` sandbox) is still a `todo!` in the base crate
    (`crates/addons/base/src/models/ir_qweb_render/ir_qweb.rs`: the engine's
    `ir.qweb` methods are not composed into the mock class). The context and
    the three template files are built/read exactly like the Python.
  - `_get_css_for_preview` (base_document_layout.py:257) — the base crate's
    `StylesheetAsset::new` is `pub(crate)`, so the web crate cannot build the
    `ScssStylesheetAsset(None, inline=...)` the Python compiles with (its
    `compile` is pub but unreachable without a constructor).
  - the seven `Stream`-returning model calls of `controllers/binary.py`
    (71/108/130/193/206/281: `ir.binary._get_stream_from`,
    `_get_image_stream_from`, `ir.qweb._get_asset_bundle`,
    `ir.attachment._to_http_stream`) — the base addon's `ir.binary` methods
    are themselves `todo!`s ("returns odoo.http.Stream — add odoo-http to the
    base crate") and the AssetsBundle object cannot travel through `Ret`;
    the hook family of http-core (docs/HTTP_DESIGN.md §4) is the lead-level
    fix.
- odoo-tools (lower crate):
  - `_local_web_translations` (controllers/utils.py:276) —
    `babel.messages.pofile.read_po`; no PO parser in the Rust dependencies
    (the `bootstrap_translations` loop around it is wired and reachable).
- Python third-party without a Rust port:
  - `res.partner._build_vcard` / `_get_vcard_file` (res_partner.py:43/91) —
    the `vobject` library (the vcard controller's zip branch is wired and
    calls the model method).
- Contract §13 (closures/callables cannot travel through `call`):
  - the registered bodies of `_web_read_group_groupby_formatter` /
    `_web_read_group_groupby_properties_formatter` (models.py:1451/1556) —
    Python returns formatter *closures*; the free functions
    (`groupby_formatter` / `groupby_properties_formatter`) serve the internal
    callers and are tested.
  - `_update_field_translations(field, changes, digest=digest_term)`
    (webclient.py:211) — a callable kwarg; needs a model-side digest enum
    like the other callable-typed params (`digest_term` itself is
    implemented and tested).
  - `_get_translation_mode`'s `case (_, translate.html_translate)` /
    `xml_translate` arms (webclient.py:139) — `TranslateSpec::Callable`
    cannot tell the two callables apart until `odoo.tools.translate` is
    ported (the arms fall through to `todo!`; "html"/"text" are reachable).
- The `Value` model:
  - `_web_read_group_fill_temporal`'s tz branch (models.py:1354) —
    timezone-aware datetimes (`ZoneInfo`) have no `Value` variant (the
    `all_timezones` membership test is ported).

## Dropped (no Rust equivalent needed)
- (unchanged from the unit status files)

## Deviations from the Python behaviour
- `Database.backup` builds the dump in memory (`dump` into a `Vec`) where
  Python streams a `tempfile.TemporaryFile` — the `send_file` result is the
  same bytes/headers; `Content-Length` of the vcard zip carries the archive
  length where Python carries the length of the last vCard (a Python quirk).
- The report-download `except` branch and `handle_export_exception` return /
  raise-with-payload where Python attaches a rendered response to the raised
  exception — an `OdooError` cannot carry a response body (documented at the
  sites; the database manager keeps the same shape).
- `render_template` renders eagerly inside the handler where Python renders
  lazily in `_dispatch`'s `flatten()` — same pipeline
  (`ir.ui.view._render_template`), same result, earlier failure point.
- The image histogram order is deterministic (sorted by RGBA bytes) where
  Pillow's `getcolors` order is unspecified — the dominant-color choice only
  differs on exact count ties.
- The pivot writer and `close()` serialize through `rust_xlsxwriter`
  (`constant_memory` and the exact xlsxwriter style set have no equivalent;
  the visible styles — bold, `#AAAAAA`/`#e9ecef` fills, the number formats —
  are reproduced).
- `db_filter`/`db_list` now behave like `odoo_http::router` (the empty-string
  `--db-filter` divergence noted above belongs to that crate).
- The svg branch of `scoped_app_icon_png` keeps the Python quirk that
  `add_padding = True` is assigned but unused.
- (see the unit status files for the unit-level deviations)

## Dependencies added
- `crates/addons/web/Cargo.toml`: `odoo-modules`, `odoo-service` (path),
  `image`, `tempfile`, `http` (workspace), and
  `rust_xlsxwriter = { version = "0.107", features = ["chrono"] }` (explicit
  version — not in the workspace list; the port of Python's `xlsxwriter`).
  `zip`, `sha2`, `mime_guess` were already listed by the units and are used
  now.

## For the integrator / the lead
- odoo-http: a cookies write-back (or a sanitize hook in the cookie parsing)
  for `_sanitize_cookies`; `getlist` semantics for multipart files
  (`upload_attachment`); the response hook (docs/HTTP_DESIGN.md §4) for the
  Stream-returning model calls (`ir.binary.*`, `ir.attachment.
  _to_http_stream`) and the AssetsBundle object (`ir.qweb.
  _get_asset_bundle`); `Response::render` staying non-Send is fine while the
  controllers render eagerly — the eager helper is the documented shape.
- odoo-orm: an SQL token for domain leaves (`company_logo`'s subselect); a
  context slot on `OdooError` (or a dedicated `UnlinkBlockedError` variant)
  for `web_unlink`; the `digest=` callable convention for
  `_update_field_translations`; `TranslateSpec::Callable` disambiguation
  once `odoo.tools.translate` is ported.
- base addon: compose the engine's `ir.qweb` methods into the mock class of
  `ir_qweb_render/ir_qweb.rs` (the database manager templates render
  database-less); a public constructor (or a free `compile_scss`) on
  `StylesheetAsset` for `_get_css_for_preview`; the `ir.binary` Stream
  methods (they need odoo-http in the base crate per their own todos).
- odoo-tools / odoo-modules: a PO parser for `_local_web_translations` (babel
  replacement); `odoo_http::router::db_list` still needs its `list_dbs` wire
  (web keeps the local composition meanwhile).
- A `vobject` replacement would complete the vCard model methods (the
  controller side is done).
- The scratch unit crates (`porting/tmp/units/web-*`) are stale now — do not
  regenerate them for this crate; the integrated crate is the source of
  truth.
