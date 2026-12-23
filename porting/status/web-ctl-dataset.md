# web-ctl-dataset
- Crate: odoo_addon_web (`crates/addons/web`)
- Source: `odoo/addons/web/controllers/dataset.py, domain.py, model.py, action.py,
  view.py, vcard.py, profiling.py, pivot.py, report.py, webclient.py`
- Status: partial (all ten files ported, 29 routes; the remaining gaps are the
  `todo!()`s listed below — cross-unit model/service calls, the xlsx/zip/sha
  dependencies, QWeb rendering and two http-core seams)

## Ported
- `src/controllers/dataset.rs` (entry): the module tree (one submodule per
  Python file under `dataset/`), `defs()` concatenating the routes in the
  Python file/method order, and the helpers the submodules share
  (`merged_params` = the dispatchers' `dict(request.params, **args)`, the
  `required_*` argument extraction with Python's `TypeError` semantics,
  `ret_records`/`ret_value` for the `Records::call` results,
  `jsonrpc_result` = `make_json_response` for jsonrpc routes (the JSON-RPC
  envelope stays with the dispatcher, docs/HTTP_DESIGN.md §3),
  `response_with_headers`, and the `render_template` seam — see Not ported).
  Tests: the full route table (29 routes: path/methods/type/auth/readonly/
  csrf/save_session asserted one by one against the Python `@route`s, the
  `auth='none' => readonly default` included), the dynamic-readonly placement,
  the `website=True`/`sitemap=False` routing extras.
- `dataset/dataset.rs`: `DataSet` — `call_kw`, `call_button` (the `isinstance
  dict and type != ''` test kept), and `_call_kw_readonly` as
  `Readonly::Dynamic` (reads the task-local request's JSON body like Python
  reads the global one, walks the method chain for the first `@api.readonly`
  implementation).
- `dataset/domain.rs`: `DomainController.validate` — `env.get` → `try_model`
  (ValidationError "Invalid model: %s" for an unknown model), `Domain::new` +
  `validate` with `except (ValueError, TypeError) => false` mapped to
  `OdooError::Internal`.
- `dataset/model.rs`: `Model.get_model_definitions` — `loads(model_names)` →
  `ir.model._get_definitions` → `dumps(...)` as a text/html body.
- `dataset/action.rs`: `Action.load`/`run`/`load_breadcrumbs` — the
  int/xmlid/path resolution of `action_id` with the two `MissingActionError`
  messages (they differ by a trailing period, kept), `_get_action_dict`,
  `MissingActionError`/`MissingError`/`AccessError` → the `{'error': str(exc)}`
  entries, the server-action `path` rule, the client-action duplicate check,
  the `'new'` record ids, the `views` (non-form/non-search) test, and the
  `act[key]`/`act[key] = v` KeyError/TypeError semantics (`dict_key`/`dict_set`).
- `dataset/view.rs`: `View.edit_custom` — ownership check
  (`custom_view.user_id == request.env.user`, AccessError with the %(view)s/
  %(user)s message carrying the login), then the `arch` write.
- `dataset/vcard.rs`: `Partner.download_vcard` — the `partner_ids` parsing
  (`isdigit` + `filter(None)`), the `partners` UnboundLocalError branch of the
  Python source reproduced, the single-partner response (text/vcard +
  Content-Length + `content_disposition`), `request.not_found()`.
- `dataset/profiling.rs`: `Profiling.profile` (collectors split/default, the
  `profile and profile != '0'` flag, the `**params` passthrough, the
  UserError → `error: %s` 500 text/plain response), `speedscope` (the ids of
  the path parameter, `.exists()` + not_found, `kwargs or
  _default_profile_params`, `_parse_params`, the memory branch with the
  base64-encoded speedscope/memory JSON, the download-json headers, the
  download-html response headers), `profile_config`.
- `dataset/pivot.rs`: `TableExporter.export_xlsx` — the FileStorage/string
  payload shapes, the `UnprocessableEntity('No data to export')` guard (→
  ValidationError, same 422), the `clean_filename` filename rule.
- `dataset/report.rs`: `ReportController.report_routes` (docids/options/context
  parsing of `**data`, the `with_context({...})` replace, the html/pdf/text
  branches with their `[0]` tuple access and Content-Type/Length headers),
  `report_barcode` (path/query parameter duality, the ValueError/AttributeError
  → 'Cannot convert into barcode.' catch, the immutable Cache-Control, the
  `download` Content-Disposition), `report_download` (the qweb-pdf/qweb-text
  table, the url split and reportname/docids extraction, the
  `decode_query`/context merge of the particular-report branch,
  `_get_report_from_name` + the `print_report_name` rule shape, the
  Content-Disposition append), `get_pdf_engine_state`.
- `dataset/webclient.rs`: `WebClient` — `bootstrap_translations` (the
  `context['lang'].partition('_')[0]`, server_wide_modules ∪
  `registry.init_modules`), `translations` (mods/lang defaults through
  `ir.http`, `cache_translation_data` context, the `cr.cache`
  `translation_data` pop, the `_get_translations_for_webclient` tuple, the
  multi_lang flag, the Cache-Control header), `version_info` (the release
  constants, the `server_version_info` Python shape `[20, 0, 0, 'final', 0]`),
  `unit_tests_suite`, `bundle` (the lang `_get_code` context update, the
  session `debug` default, the `_get_asset_nodes` tag/src list);
  `ModelTranslations` — `_get_translation_mode` (the pure match on the
  `FieldDef`), `get_translation_for_field` (base lang, `_get_active_langs`
  sorted/mapped, the target-lang fallback, the languages dict, the
  xml/structured_html and html/text branches), `save_translation_for_field`
  (the `en_US is None / not in langs` fallback).

## Not ported (todo!() in code)
- `dataset.rs:32/38` `service_call_kw` — `odoo.service.model.call_kw` (unit
  service-rpc; the `web` addon crate does not depend on `odoo-service` yet).
- `dataset.rs:40`, `action.py:47/49/57` — `utils.clean_action` (unit
  web-ctl-session).
- `vcard.py:25` — the `zipfile.ZipFile` of several partners (needs the `zip`
  dependency on the web addon).
- `pivot.py:24-95` — the `xlsxwriter` workbook and the response it feeds
  (needs an xlsx writer; `rust_xlsxwriter` is not in the workspace either).
- `profiling.py:62` — `httprequest.url_root` (the port's `HttpRequest` does
  not expose it).
- `profiling.py:48/65`, `webclient.py:101` — `request.render(...)`, through
  the shared `render_template` seam: http-core's `Response::render` future is
  not `Send` (it holds `&Response` across its await while `ResponseBody`
  carries an axum body that is `!Sync`), so a `Handler` future cannot call it;
  it would `todo!()` at run time anyway (no ir.qweb engine yet).
- `pivot.py`/`report.py` — nothing else; the routes exist and parse/refuse.
- `report.py:146` — `safe_eval(report.print_report_name, {'object': obj,
  'time': time})`: the evaluation context needs a recordset, which `Value`
  cannot carry.
- `report.py:152-159` — `dispatcher.serialize_exception` (unit http-dispatch)
  and `raise InternalServerError(response=res)` (an `OdooError` cannot carry a
  response body); the `except` branch logs the warning through
  `odoo::logging::Logger` and then todos.
- `webclient.py:40-45` — `modules.Manifest.for_addon` (unit modules-graph) and
  `utils._local_web_translations` (unit web-ctl-session); the loop iteration
  helper is the todo.
- `webclient.py:128` `digest_term` — `sha256(term.encode()).hexdigest()`
  (`sha2` is in `[workspace.dependencies]`, not in the addon's list).
- `webclient.py:139` — the `translate.html_translate` vs `xml_translate`
  distinction: `FieldDef::TranslateSpec::Callable` cannot tell the two
  callables apart (`odoo.tools.translate` is not ported).
- `webclient.py:211` — `digest=digest_term` in
  `_update_field_translations`: a callable kwarg cannot travel through
  `Records::call`.

## Dropped (no Rust equivalent needed)
- `vcard.py:18` — `importlib.util.find_spec('vobject') is None` → UserError:
  a check of the Python import machinery; the vCard serialization lives in
  `res.partner._get_vcard_file` (the web model unit), which owns its own
  dependency needs.
- `dataset.py:31/37` — `threading.current_thread().rpc_model_method = ...`:
  no thread attributes in the async port (the same drop http-core made for
  `current_thread().uid/.url`).
- `report_barcode`'s `ref:` comment line of the Python docstring; the samples
  are kept as a ```text fence (rustdoc would compile the indented block as a
  doctest).

## Deviations from the Python behaviour
- `_call_kw_readonly` cannot raise `NotFound` through `Readonly::Dynamic`
  (`fn(&Route, &RouteArgs) -> bool`): a missing `params`/`model`/method falls
  back to read/write (the later `call_kw` fails on the missing model anyway).
  The JSON body is read through `root::request_opt()` (the task-local
  request), which the router's evaluation point must have set.
- `MissingArgumentError` messages: the `TypeError` texts of the JSON-RPC
  parameter binding are approximated
  (`<fname>() missing 1 required positional argument: '<name>'`).
- werkzeug exceptions with no `OdooError` variant: `BadRequest` (400,
  action.py:108/110) → `OdooError::internal` (500); `UnprocessableEntity`
  (422, pivot.py) → `OdooError::validation` (422, same status);
  `HTTPException(description=...)` (500, report.py) → `OdooError::internal`.
- `download_vcard`: the `<model(...)>` converter's record arrives as a database
  id through `RouteArgs` (the routing map's shape) and is browsed here; the
  uploaded-file detection of `export_xlsx` is the `filename` key of the port's
  multipart-file objects.
- `load_breadcrumbs`: `act[key]` on a missing key raises the `KeyError`-shaped
  internal error like Python; `run()` results that are not dicts keep the
  Python falsiness (`False`).
- The QWeb contexts of `speedscope`/`profile_config` carry the profile ids
  where Python carries the recordset (`Value` cannot hold one; `render`
  itself is a todo until ir.qweb lands).
- `json_dumps` (http-core's formatter) keeps Python's separators but not
  `ensure_ascii=True` (the same deviation as `make_json_response`).
- `report_download` accepts `token`/`readonly` query parameters and ignores
  them (as the Python signature does); the port's `decode_query` hand-parses
  the URL query like `urllib.parse.parse_qsl` (percent escapes, `+` as space,
  UTF-8, first value wins).
- `bundle`: the session `debug` falls back to `false` when the key is absent
  (the typed `Session::debug` accessor of http-session would give the same).

## Dependencies added
- None (the addon `Cargo.toml` is generated and shared; see For the
  integrator). The port uses only the crate's existing dependencies; the
  logging goes through `odoo::logging::Logger` (no `log` dependency needed)
  and the query-string decoding is a local RFC-compliant parser (no
  `form_urlencoded` dependency needed).

## For the integrator
- Add `odoo-service` to `crates/addons/web/Cargo.toml` and replace the body of
  `service_call_kw` in `dataset/dataset.rs` with
  `odoo_service::model::call_kw(&env.model(model_name), name, &args, &kwargs)`.
- `utils.clean_action` (unit web-ctl-session) at the four todo sites:
  `dataset/dataset.rs` (call_button), `dataset/action.rs` (load ×2, run).
- `utils._local_web_translations` + `odoo.modules::Manifest::for_addon` at
  `bootstrap_addon_translations` (webclient.rs).
- Add `zip` (workspace) for the vcard zip branch, `rust_xlsxwriter`
  (workspace, new) for the pivot workbook, `sha2` (workspace) for
  `digest_term`.
- `serialize_exception` (unit http-dispatch) in the `report_download` except
  branch, plus a way for an `OdooError` to carry the InternalServerError JSON
  body the Python raises with.
- `render_template` (entry): replace with `req.render(template, qcontext,
  true).await` once http-core's `Response::render` future is `Send`
  (its `&Response`-across-await + `!Sync` body) and ir.qweb exists; the
  profiling `url_root` value needs an `HttpRequest::url_root()` (or
  equivalent) first.
- `webclient.rs`: the `TranslateSpec::Callable` distinction
  (structured_html/xml) once `odoo.tools.translate` is ported; the
  `digest=` callable of `_update_field_translations` needs a calling-convention
  hook (a model-side digest enum, like the other callable-typed params).
- This unit's scratch crate was regenerated once at session start
  (`make_unit_crates.cmd web-ctl-dataset`): its http-core/odoo-orm snapshots
  predated the http-core commit and had empty stub files. The
  "workers never regenerate" rule (UNIT_WORKFLOW) landed after that; the
  scratch crate under `porting/tmp/` is not committed, and the real files of
  the unit were only ever the ones listed above.

## Integration pass (2026-12-23)
- `service_call_kw` → `odoo_service::model::call_kw`; the four
  `utils.clean_action` sites call `session::utils::clean_action`; the vcard
  zip branch uses the `zip` crate; `digest_term` is `sha2`; `profiling`'s
  `url_root` is built from `httprequest().host()` (http scheme, root mount).
- The pivot `export_xlsx` workbook is ported on `rust_xlsxwriter` (the carry
  queue, measure headers, `set_column`, data rows, filename + headers); the
  report `except` branch answers the 500 with the
  `dispatcher.serialize_exception` payload.
- `bootstrap_addon_translations` uses `odoo_modules::module::
  manifest_for_addon` + `file_path` + `session::utils::
  _local_web_translations` (whose body stays a `todo!` — PO parser).
- Still `todo!`: the `digest=` callable of `_update_field_translations`, the
  html/xml translate distinction, and the safe_eval recordset context —
  calling-convention / lower-crate gaps (see `web-integration.md`).
