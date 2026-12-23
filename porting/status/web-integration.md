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
  `_sanitize_cookies` is implemented on the odoo-http sanitize hook (below).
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
- `_render_template` (database manager) renders now: the three template files
  are read into the `templates` dict like the Python, `load(template_name)`
  returns `(source, template_name)` (the trees travel serialized — the base
  side parses them), and the call goes to
  `odoo_addon_base::models::ir_qweb_render::ir_qweb::render` — the
  `MockIrQWeb` sandbox with the engine's `ir.qweb` methods composed into the
  mock class (base-side entry below). The context keys the templates evaluate
  (`manage`/`insecure`/`list_db`/`langs`/`countries`/`pattern`/`databases`/
  `incompatible_databases`/`error`) are all built as before.
- `_get_css_for_preview` (base_document_layout.py:257) compiles the inline
  scss through `odoo_addon_base::models::assetsbundle::compile_inline_scss`
  (the `ScssStylesheetAsset(None, inline='// css_for_preview')` shape; the
  compile errors surface as `OdooError`). Tested: empty scss → `''`, variable
  evaluation, syntax error → error.
- Object tokens for the Stream/AssetsBundle model calls (docs/ORM_DESIGN.md
  §11, the lead integration pass of 2026-12-23):
  - `ir.attachment._to_http_stream` (ir_attachment/crud.rs) builds the
    `odoo_http::stream::Stream` — the filestore path branch (`stat.st_mtime`
    as the datetime the port's Stream carries), the `url` branch through
    `Stream::new` (whose addon-file shortcut now runs, `router::root()::
    get_static_file` having been ported), and the `raw` data branch — and
    answers `Ret::Value(odoo::tokens::to_token(stream))`.
  - `ir.binary._record_to_stream` / `_get_stream_from` /
    `_get_image_stream_from` / `_get_placeholder_stream` /
    `_get_filename_from_record` (mixins/ir_binary.rs) are ported step by
    step, all answering the `Stream` as an object token; the internal model
    calls (`_record_to_stream`, `_to_http_stream`, `_get_placeholder_stream`,
    `_get_stream_from`) go through `Records::call` and take the tokens back
    with `from_token::<Stream>`, so addon overrides keep working. The
    conditional GET of `_get_image_stream_from` is an `is_resource_modified`
    port (the public pieces of `odoo_tools::send_file` plus an inlined
    `unquote_etag`); the download-name post-processing is
    `finalize_download_name` (tested), `guess_extension` being the same
    `mime_guess` lookup as `odoo_tools::mimetypes::_guess_extension` (that
    one is private).
  - The `record` arguments travel as the `(model_name, ids)` pair
    (`ir_binary::record_arg`): a `Records` cannot cross `Records::call`
    (docs/ORM_DESIGN.md §14). The bodies re-browse the pair on the
    environment of the call, so a caller that passed a `with_context`-ed
    record in Python applies that context on the recordset it calls the
    method with — the web controllers carry `download_attachments` on the
    `ir.binary` recordset (comments at each site).
  - `ir.qweb._get_asset_bundle` (ir_qweb_2/assets.rs) builds the
    `AssetsBundle` (`AssetsBundle::new` of the base-assets unit) and answers
    its token.
  - The web controllers take the objects back with `from_token`:
    `content_common` (binary.py:71), `content_assets` (:108 and the
    generation block of :130 — version check, redirect to the last version,
    `bundle.css()`/`.js()`/`.bin()`, then `_get_stream_from` on the produced
    attachment; the bundle is released from the token registry and unwrapped
    from its `Arc`, because the port's `css()` takes `&mut self`),
    `content_image` (:193 and the :206 placeholder branch), `company_logo`
    (:281 `_to_http_stream`).
  - `upload_attachment` (binary.py:222) reads
    `httprequest.files.getlist('ufile')` through the new
    `Request::get_http_files` of odoo-http and passes the uploaded bytes to
    `_upload_file` (the binary-value convention of the base crate;
    `filename`/`content_type` travel in the vals, like before).
  - `_sanitize_cookies` (web/models/ir_http.rs) is implemented on the new
    odoo-http convention: `Request::cookies` is now an async accessor that
    runs `registry['ir.http']._sanitize_cookies` on the parsed dict once the
    database is known (requestlib.py:230), the hook *returning* the
    sanitized dict (`None` = unchanged — the write-back Python does by
    mutating the `MultiDict` in place; the base hook stays `pass`), and the
    result is cached like the Python `cached_property` (the first access
    wins). The `cids` normalization is the existing `sanitize_cids`. The two
    odoo-http call sites (router `set_session_and_dbname`, session
    `finalize`) were switched to the awaited accessor, and base's
    `request_cookie_tz` (res_users/check_identity.rs + its call site in
    auth.rs) was adapted mechanically to the async accessor — outside the
    listed scope, forced by the API change.

## Not ported (todo!() still in code — 9 markers in the web crate, by owner)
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
  - CLOSED (integration pass, 2026-12-23): the database-manager
    `_render_template` (controllers/database.py:124) now renders — the base
    crate's `ir_qweb_render::ir_qweb::render` composes the engine's `ir.qweb`
    methods into the `MockIrQWeb` class and interprets the templates (the new
    `ir_qweb_render/interpreter.rs`: Rust has no eval of the generated python
    code, so the sandbox walks the tree over the *compiled* expressions —
    same directive order, same text-buffer/whitespace semantics, same
    `escape`/`_render_attributes` post-processing; the directives the
    database manager uses — `t-if/elif/else`, `t-foreach/t-as`, `t-out`,
    `t-set`, `t-call`, `t-att*` — are all covered, with 20+ rendering tests).
    Still `todo!` in that sandbox: `MockIrQWeb._load` / `_preload_trees`
    (the loader callable cannot travel through the `Object` context — the
    interpreter carries it), and the directives the mock forbids or that need
    records (`t-groups` needs `env.user`, `t-lang`, fields/widgets/assets
    raise the mock `NotImplementedError` messages). The registry-backed
    `ir.qweb._render` (unit base-ir-qweb) keeps its own `todo!` — the
    interpreter serves only the database-less `render()`.
  - CLOSED (integration pass, 2026-12-23): `_get_css_for_preview` compiles —
    the base crate exposes `assetsbundle::compile_inline_scss(env, inline,
    source)` (the `ScssStylesheetAsset(None, inline=...)` constructor shape).
    `StylesheetAsset.compile` now prefers the pure-Rust `grass` compiler —
    the stand-in for Python's `libsass` binding — and falls back to the
    external `sassc` command like Python without the `sass` package
    (`precision=8` has no grass equivalent, grass is dart-sass arithmetic;
    `include_paths=[bootstrap_path]` and `output_style='expanded'` are kept).
  - CLOSED (lead integration pass, 2026-12-23): the seven `Stream`-returning
    model calls of `controllers/binary.py` (71/108/130/193/206/281:
    `ir.binary._get_stream_from`, `_get_image_stream_from`,
    `ir.qweb._get_asset_bundle`, `ir.attachment._to_http_stream`) — the base
    addon builds the `odoo_http::stream::Stream` / `AssetsBundle` objects and
    answers object tokens (`odoo::tokens::to_token`, docs/ORM_DESIGN.md
    §11); the controllers take them back with `from_token`. Only the
    `company_logo` subselect of :274 stays below (odoo-orm).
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
- The Stream tokens (lead pass): `Stream.last_modified` always carries a
  datetime (the port's constructors convert the timestamps), so the
  `isinstance(stream.last_modified, (int, float))` conversion of
  `_get_image_stream_from` has no equivalent; `quality` is clamped to
  `0..=255` (a Python quality > 255 would error inside Pillow); an unset
  attachment checksum reads as the `etag=True` default (`StreamEtag::Auto`)
  instead of passing an empty string down to `send_file`.
- The record-argument convention of `ir.binary` (`(model, ids)` pairs,
  re-browsed on the call environment): same lookups, same context — the
  caller carries the record's context on the recordset it calls with.
- `_sanitize_cookies` mutates nothing in place: the hook returns the
  sanitized cookies dict and `Request::cookies` replaces its cached value
  with it (the Python `MultiDict` mutation, as a return value); a cookie
  read before the database is set is never sanitized, exactly like the
  Python `cached_property` caching the first access.
- `upload_attachment` passes the uploaded bytes to `_upload_file` where
  Python passes the whole `FileStorage` (the base crate's documented
  binary-value convention for that argument).
- The database-manager templates render through the base crate's
  `ir_qweb_render::interpreter` (the `MockIrQWeb` sandbox): Python compiles
  each template to python source and `eval`s it; Rust cannot eval, so the
  sandbox walks the template tree applying the directive semantics of the
  compiled code (same order, same text-buffer whitespace handling, same
  escaping and attrs post-processing; expressions and format strings run the
  *compiled* `values[...]`/`values.get(...)` code on safe_eval). Documented
  interpreter-side deviations: the two QwebContent slots (`t-set` and
  `t-call` body content) render eagerly over the same values snapshot (same
  string); namespaced elements behave like the engine (its `el.nsmap` helper
  is a `todo!`); printf specifiers other than `%s`/`%%` in `t-attf` formats
  are rejected; `t-groups`/`t-lang` are honest `todo!`s (records/other
  languages); fields, widgets and assets raise the mock
  `NotImplementedError` messages, exactly like the Python sandbox.
- `ScssStylesheetAsset.compile` uses the pure-Rust `grass` compiler as the
  `libsass` stand-in: `precision=8` has no grass option (dart-sass
  arithmetic), and the exact libsass output formatting can differ (grass
  emits dart-sass-style expanded output and a source-map comment).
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
- `crates/addons/base/Cargo.toml` (this integration pass):
  `grass = "0.13"` — explicit version, not in `[workspace.dependencies]`;
  the pure-Rust SCSS compiler standing in for Python's `libsass` binding in
  `ScssStylesheetAsset.compile` (the external `sassc` fallback is unchanged).
- `crates/addons/base/Cargo.toml` (lead pass, 2026-12-23): `mime_guess`
  (workspace) — `ir.binary._get_stream_from` guesses the download extension
  of a mimetype (`mimetypes.guess_extension`); `odoo_tools::mimetypes::
  _guess_extension` is private, the lookup is the same `mime_guess` call.

## For the integrator / the lead
- DONE in the lead pass of 2026-12-23 (see Integration pass): the odoo-http
  cookies sanitize hook (async `Request::cookies`), the multipart `getlist`
  (`Request::get_http_files`), and the object-token flow for the
  Stream/AssetsBundle-returning model calls (`ir.binary.*`,
  `ir.attachment._to_http_stream`, `ir.qweb._get_asset_bundle`) with their
  web controller call sites. `Response::render` staying non-Send is fine
  while the controllers render eagerly — the eager helper is the documented
  shape.
- odoo-http, optional cleanups: hoist the inlined `unquote_etag` of
  `ir_binary::is_resource_modified` into `odoo_tools::send_file` (its twin
  is private there); `Stream::new`'s URL branch reads the Host header of the
  *task-local* request — fine for real traffic, an empty host outside a
  request.
- base addon: DONE this pass — the engine's `ir.qweb` methods are composed
  into the mock class of `ir_qweb_render/ir_qweb.rs` and the sandbox renders
  the database-manager templates (`ir_qweb_render/interpreter.rs`);
  `assetsbundle::compile_inline_scss` serves `_get_css_for_preview`; the
  `ir.binary` Stream methods and `ir.attachment._to_http_stream` are ported
  (object tokens); `ir.qweb._get_asset_bundle` builds the bundle. Still
  open here: the registry-backed `ir.qweb._render` (unit base-ir-qweb, its
  own `todo!`), the `AssetsBundle`-consuming seams of
  `ir_qweb_2/assets.rs` (`_generate_asset_links`, the `_pregenerate_*`
  helpers, `module_static_path` — owned by the base-assets worker), and the
  recordset-taking `ir.qweb.field.*` converters (base-ir-qweb-render status
  file). The owner of `porting/status/base-ir-qweb-render.md` may want to
  sync its "For the integrator" section with this pass.
- The two one-line adaptations outside the listed scope, forced by the
  odoo-http API change: `request_cookie_tz` (base
  res_users/check_identity.rs) became async, and its call site in
  res_users/auth.rs gained the `.await`. Three mechanical unblocks in
  concurrent units' files (each crate did not compile without it):
  `crates/core/odoo-modules/src/translate_io/po.rs` was missing its
  `use indexmap::IndexMap;`, `crates/addons/web/src/controllers/session/
  utils.rs` its `use std::io::Read as _;`, and
  `odoo_modules::translate::stored`'s two `digest` parameters gained
  `+ Send + Sync` on their `dyn Fn(&str) -> String` (the async model methods
  hold the digest across awaits; the sibling callbacks of terms.rs are
  plain `fn` pointers, always Send+Sync). Everything else of the pass is in
  the files the task listed (odoo-http src, base ir_binary.rs /
  ir_attachment/crud.rs / ir_qweb_2/assets.rs, web binary.rs / ir_http.rs)
  plus the `mime_guess` dependency line above.
- odoo-orm: an SQL token for domain leaves (`company_logo`'s subselect); a
  context slot on `OdooError` (or a dedicated `UnlinkBlockedError` variant)
  for `web_unlink`; the `digest=` callable convention for
  `_update_field_translations`; `TranslateSpec::Callable` disambiguation
  once `odoo.tools.translate` is ported.
- WORKSPACE BREAKAGE (2026-12-23, the qweb-mock pass) — RESOLVED: the
  `impl Add<LazyGettext> for String` of
  `odoo-modules/src/translate/lazy.rs:643` removed the operand coercion for
  `String + &String` workspace-wide (`String` gained a second foreign `Add`
  candidate), so every `String + &String` expression failed with E0277. The
  qweb-mock pass switched its own site to `format!`
  (`assetsbundle/stylesheets.rs`, the `sass_get_source_matches_python`
  assertion) and the res_partner unit fixed its test the same way
  (`tests.rs:121`) — `c.cmd test -p odoo_addon_base` and
  `c.cmd test -p odoo_addon_web` are green again. A new `impl Add<...> for
  String` in any crate will re-break every such expression.
- odoo-tools / odoo-modules: a PO parser for `_local_web_translations` (babel
  replacement); `odoo_http::router::db_list` still needs its `list_dbs` wire
  (web keeps the local composition meanwhile).
- A `vobject` replacement would complete the vCard model methods (the
  controller side is done).
- The scratch unit crates (`porting/tmp/units/web-*`) are stale now — do not
  regenerate them for this crate; the integrated crate is the source of
  truth.
