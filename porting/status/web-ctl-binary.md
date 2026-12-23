# web-ctl-binary
- Crate: odoo_addon_web
- Source: odoo/addons/web/controllers/binary.py, odoo/addons/web/controllers/export.py
- Status: complete (all symbols of both files ported; the remaining gaps are
  the `todo!()`s listed below — the model calls that return an
  `odoo.http.Stream` / an `SQL` object / the AssetsBundle, the uploaded-file
  accessor, the xlsx serialization and `serialize_exception`)

## Ported
- `src/controllers/binary.rs`: the port of `binary.py` — `clean`;
  `BAD_X_SENDFILE_ERROR` (with the `format` escapes rendered); the `Binary`
  controller as routes + handlers (`content_filestore` with the x-sendfile
  error log, `content_common` incl. the `str2bool(download)`,
  `replace_exceptions(UserError, by=not_found())` shape, the
  unique/nocache `send_file_kwargs` logic and the `access_token` →
  `stream.public` flag, `content_assets` incl. the asset search domain, the
  readonly-cursor rollback + `Registry::cursor(false)` dance, the `.map`
  not-found, the `_parse_bundle_name` 4-tuple and the css/js/binary/extension
  flags, `content_image` incl. the `UserError` fallback branch
  (`image_guess_size_from_field_name`, `web.image_placeholder` ref),
  `upload_attachment` (the `_upload_file`/`_post_add_create` calls, the
  Safari NFD normalization of the uploaded name —
  `unicodedata.normalize('NFD', ...)` → `filename.nfd().collect::<String>()`
  through the `unicode-normalization` crate the integrator added —, the
  AccessError / Exception branches, `clean(filename)`), `company_logo` (the
  no-db static logo, the `env(user=session.uid or SUPERUSER_ID, su=True)`
  environment, the `search_fetch` domain, the `/svg` extension, the blanket
  `except` fallback to the plain Odoo logo) and `get_fonts` (the font
  directory listing, the `filter_ext` file_open, base64 through
  `BinaryBytes::to_base64`); `defs()` lists the 32 routes of `binary.py` in
  the Python order and appends `export::defs()`.
- `src/controllers/binary/export.rs`: the port of `export.py` —
  `none_values_filtered` + `allow_empty_iterable` + `OPERATOR_MAPPING` as the
  aggregate functions (`max`/`min` with the None filtering and the empty
  → None, `sum` with the Python int/float-ness and the TypeError on `None`,
  `bool_and`/`bool_or` with None falsy and the empty-iterable results);
  `GroupsTreeNode` (the ordered children keyed by the groupby value compared
  with Python `==`, `count` accumulation down the leaf path,
  `_get_aggregate` with the `''` filtering, `_get_avg_aggregate` with the
  count-weighted child sums, `_get_aggregated_field_names` with the `.id`
  rename and the nested/unknown-field skips, the memoized
  `aggregated_values` with the `zip(*data)` column truncation and the
  StopIteration shape, `child` / `insert_leaf`);
  `ExportRows` (`split_every(IN_MAX, ids)` batches, the per-batch
  `export_data(...).get('datas', [])` + `invalidate_recordset()`);
  `ExportXlsxWriter` / `GroupExportXlsxWriter` — the constructor's
  `res.currency` decimal_places read, the styles as `XlsxStyle`, `write`
  (with the xls_rowmax/xls_colmax UserErrors), `write_cell` (binary → base64,
  containers → `str()`, the 32767-char message, `\r` → space, date/datetime
  styles, float vs monetary by field type), `write_group` /
  `_write_row` / `_write_group_header` (the tuple group names, the
  `Undefined` label, the `'    ' * depth` indent + ` (count)`, the per-type
  header styles, the str() of non-numeric aggregates) all producing the
  structured `XlsxContent` (the serialization itself is a `todo!`);
  `ExportFormat` as the `Csv`/`Excel` enum (`content_type`, `extension`,
  `filename` with the `ir.model._get` description, `base` with the full
  `json.loads` → itemgetter → with_context → fields/type fixups →
  columns_headers → browse/search → the grouped path (export_data rows,
  groupby_type, the native-id mapping, record_to_group, grouped_rows,
  insert_leaf) → the `_logger.info` line → the `clean_filename` +
  `content_disposition` + Content-Type response); the `Export` controller
  routes (`formats` reporting the missing-xlsxwriter error, `get_fields`
  with the full fields_get/import_compat/parent_field/exportable/
  `_get_property_fields`/sort/params-tree logic, `namelist` with the
  mapped/filtered calls) and `web_export_csv` / `web_export_xlsx` with the
  `except Exception` handler; `CSVExport.from_data` — the full RFC 4180
  QUOTE_ALL writer (doubled quotes, `\r\n` terminator, UTF-8) with the
  None/False → '', bytes → utf-8 decode and the `=`,`-`,`+` formula guard.
- Tests (19): `clean`, the rendered BAD_X_SENDFILE_ERROR, the
  `content_disposition` usage, `merged_params` (path args overlay the
  kwargs), the NFD normalization of the Safari branch (é → e + U+0301, NFC
  input decomposed, ASCII/CJK unchanged — binary.py:231), the whole route
  table of `defs()` against the `@route` decorators of both Python files, all
  five aggregates, `_get_aggregated_field_names`, the leaf
  `aggregated_values` (transpose + '' filtering), the `insert_leaf`/`child`
  tree (order, counts, leaf data, same-key children), the avg-over-children
  aggregate, the unsupported aggregator, the monetary number format,
  `write_cell` conversions, the csv cell conversions and the QUOTE_ALL
  writer.

## Not ported (todo!() in code)
- `Binary.content_common` — `ir.binary._get_stream_from` (binary.py:71) — a
  model method returning an `odoo.http.Stream`, which `Ret` (value or
  recordset) cannot carry; the ORM calling convention needs a hook (same
  shape problem as `Request::redirect` in http-core). The `_find_record`
  call and everything after the stream construction are ported.
- `Binary.content_assets` — `ir.binary._get_stream_from` (binary.py:108),
  same reason; and `ir.qweb._get_asset_bundle` (binary.py:130) — returns the
  AssetsBundle object the version check / `bundle.css()`/`.js()`/`.bin()` /
  final stream hang off (unit web-assets / assetsbundle).
- `Binary.content_image` — `ir.binary._get_image_stream_from`
  (binary.py:193 and the fallback at binary.py:206) — returns a Stream.
- `Binary.upload_attachment` — `httprequest.files.getlist('ufile')`
  (binary.py:222) — the port has no files accessor (unit http-core;
  `get_http_params` keeps one value per key, `getlist` collects every part).
- `Binary.company_logo` — `res.users._as_query(...).subselect(SQL(...))`
  (binary.py:274) — a model method returning an `SQL` object.
- `Binary.company_logo` — `ir.attachment._to_http_stream` (binary.py:281) —
  returns a Stream.
- `ExportXlsxWriter.close` (export.py:222) — needs an xlsx writer
  (`xlsxwriter` crate) and the zip container; the row/cell/style conversion
  logic is fully ported into `XlsxContent`.
- `handle_export_exception` — `dispatcher.serialize_exception`
  (export.py:546) — unit http-dispatch (the ported `OdooError` carries no
  traceback).

## Dropped (no Rust equivalent needed)
- `ExportXlsxWriter.write_cell`'s `except UnicodeDecodeError` UserError
  branch (export.py:246) — unreachable: base64 encoding cannot raise
  UnicodeDecodeError.
- binary.py:155-156 `if stream is None: raise request.not_found()` after the
  asset generation — unreachable while `_get_asset_bundle` is a `todo!` (the
  None path diverges there); the check is restored together with the bundle.
- The `functools.cached_property` / `functools.wraps` machinery — replaced by
  a `Mutex` memo and plain functions.
- `with replace_exceptions(...)` / `nullcontext` — replaced by the port's
  `match` shapes (documented inline).

## Deviations from the Python behaviour
- The Python `Controller` classes (`Binary`, `Export`, `CSVExport`,
  `ExcelExport`) become routes + handlers (docs/HTTP_DESIGN.md §3);
  `ExportFormat` (a plain mixin) becomes the [`ExportFormat`] enum with a
  `Csv` and an `Excel` variant, and `CSVExport`/`ExcelExport` are their route
  handlers. Route inheritance (`ExportFormat` methods being routed through
  the subclasses) is expressed by one explicit `Route` per Python `@route`,
  in file order: `/web/export/{formats,get_fields,namelist}` are the methods
  of `Export`, `/web/export/csv` of `CSVExport`, `/web/export/xlsx` of
  `ExcelExport`.
- `methods: &[]` (all HTTP methods allowed) wherever the Python decorator
  passes no `methods` kwarg; `readonly`/`save_session`/`cors`/`auth`/`type`
  are literal.
- The handlers of the `type='jsonrpc'` routes (`get_fonts`, `formats`,
  `get_fields`, `namelist`) return the JSON-serialized plain result value as
  a Response (Python returns the value and the dispatcher wraps it in
  `{"jsonrpc", "id", "result"}`) — the envelope must be applied by the
  http-dispatch unit (see For the integrator).
- `formats()` reports the xlsx error (`"XlsxWriter 0.9.3 required"`)
  unconditionally: the port's xlsx serialization is a `todo!`, so this is the
  honest value of the `import xlsxwriter` check.
- Logging goes through `odoo::logging::Logger::new("odoo.addons.web.
  controllers.{binary,export}")` — the port of `logging.getLogger(__name__)`;
  the `log` crate is not a dependency of the addon crates.
- The `Content-Disposition` / `Content-Type` headers of the export response
  are inserted on the `Response` directly instead of going through
  `make_response(headers=[...])` — the `http` crate (whose `HeaderMap`
  `make_response` takes) is not a dependency of the addon crates.
- `insert_leaf` reads `group['__count']` without popping it (the caller does
  not reuse the dict, so the `pop` has no observable effect).
- `zip(*self.data)` is reproduced by truncating the columns at the shortest
  row; a field name running past the width raises (the Python `StopIteration`)
  instead of returning a column.
- `ExportRows` is pulled batch by batch (`batches()` + `batch_rows()`) instead
  of being a lazy generator; each batch is still processed separately and the
  recordset invalidated, so memory behaviour matches for the consumers here.
- `base()`'s native-id bookkeeping is keyed by the Python `str()` of the id;
  the port's ids are integers (`Id::Db`), so the "some models have string
  IDs" caveat of the Python comment collapses.
- `content_assets` maps every `OdooError::Internal` from `_parse_bundle_name`
  to the 404 (Python catches only `ValueError`; `ValueError` maps to
  `OdooError::Internal` in this port).
- `content_image`'s `int(width)`/`int(height)` use `Value::to_i64` (returns
  None where Python raises ValueError; the caller maps it to an internal
  error).

## Dependencies added
- None by this unit (the task forbids editing `crates/addons/web/Cargo.toml`).
  The integrator has since added `unicode-normalization`, `chrono` and
  `regex` (`{ workspace = true }`) to the addon manifest; the NFD
  normalization of `upload_attachment` (binary.py:231) now uses
  `unicode_normalization`.

## For the integrator
- `src/controllers/binary.rs` declares its submodule with
  `#[path = "binary/export.rs"] pub mod export;` (needed because the unit
  crate loads `binary.rs` through a `#[path]`, which changes the child-module
  directory); `binary::defs()` appends `export::defs()` — the order of
  `defs()` is the Python file order (binary.py's 32 routes, then export.py's
  5).
- The unit scratch crate (`porting/tmp/units/web-ctl-binary`, generated
  18:28) predates the addon-manifest dependency update (19:59), so
  `u.cmd web-ctl-binary check` currently fails with exactly one cause:
  `error[E0432]: unresolved import unicode_normalization`. Re-running
  `porting\scripts\make_unit_crates.cmd web-ctl-binary` (which copies the
  addon manifest's `[dependencies]`) fixes it; the code itself is verified:
  with the crate handed to rustc via
  `cargo rustc --manifest-path porting\tmp\units\web-ctl-binary\Cargo.toml
  --lib -- --extern unicode_normalization=<rlib under target\debug\build\
  unicode-normalization\...\out\>` the lib compiles with zero errors and zero
  warnings, and the same for `--tests`, whose harness passes 19/19 (as of the
  unit state above; a plain `u.cmd web-ctl-binary test` needs the
  regeneration first).
- An xlsx writer (`rust_xlsxwriter` or `xlsxwriter`) plus a zip container is
  needed for `ExportXlsxWriter::close` (export.py:222): the workbook is
  already fully described by `XlsxContent` (cells with `XlsxStyle`, the
  column width, the monetary `#,##0.000…` number formats via
  `monetary_num_format()`).
- `dispatcher.serialize_exception` (unit http-dispatch) for the
  `/web/export/csv|xlsx` error payloads (`handle_export_exception`); the
  payload currently becomes the message of an `OdooError::Internal` because
  the port has no generic HTTP-exception variant.
- A hook for the model methods that return non-Value objects
  (`ir.binary._get_stream_from` / `_get_image_stream_from`,
  `ir.attachment._to_http_stream`, `res.users._as_query`,
  `ir.qweb._get_asset_bundle`) — same shape problem as the `_redirect` hook
  noted in porting/status/http-core.md. Each call site is a one-line
  `todo!` clearly marked in `binary.rs`.
- `httprequest.files` (unit http-core) for `upload_attachment` — `getlist`
  semantics (every multipart part named `ufile`), today only reachable
  through `get_http_params`' single-value map.
- The JSON-RPC envelope for `type='jsonrpc'` routes (unit http-dispatch): the
  handlers return the serialized result; the dispatcher must wrap it in
  `{"jsonrpc": "2.0", "id": ..., "result": ...}`.
- Runtime dependencies on the `base` addon models through dynamic calls:
  `ir.binary` (`_find_record`, `_get_stream_from`, `_get_image_stream_from`),
  `ir.asset` (`_get_asset_bundle_url`, `_parse_bundle_name`), `ir.attachment`
  (`search`, `search_fetch`, `_upload_file`, `_post_add_create`,
  `_to_http_stream`), `ir.qweb` (`_get_asset_bundle`), `ir.model._get`,
  `ir.exports` (`_get_property_fields`, `_get_fields_info`),
  `res.currency._read_group`, `res.users._as_query`, plus the recordset
  methods `export_data`, `formatted_read_group`, `fields_get`,
  `_is_an_ordinary_table`, `_rec_name_fallback`, `mapped`, `filtered`,
  `invalidate_recordset` — all called by name through `Records::call`, so
  they resolve once the ORM/`base` units land.
- `Stream::from_path('web/static/img/logo.png')` etc. resolve addon resources
  through `file_path` — they need the addons path to contain the web addon
  data at runtime.

## Integration pass (2026-12-23)
- `ExportXlsxWriter::close` serializes the recorded `XlsxContent` with
  `rust_xlsxwriter` (explicit-version dependency; the nine formats map to
  `XlsxFormats`), and `handle_export_exception` uses
  `odoo_http::dispatcher::serialize_exception`.
- The `Stream`-returning model calls (`ir.binary._get_stream_from` /
  `_get_image_stream_from`, `ir.qweb._get_asset_bundle`,
  `ir.attachment._to_http_stream`), `httprequest.files.getlist` and the
  `res_id IN subselect` domain leaf keep their `todo!`s — odoo-http /
  odoo-orm / base-crate gaps, itemized in `web-integration.md`.
