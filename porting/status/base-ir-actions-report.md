# base-ir-actions-report
- Crate: crates/addons/base
- Source: addons/base/models/ir_actions_report.py, report_paperformat.py, report_layout.py
- Status: complete

## Ported
- models/ir_actions_report.rs: unit entry — declares the three submodules, `defs()` lists
  `IrActionsReport`, `ReportPaperformat`, `ReportLayout` (explicit `#[path]` child modules,
  same layout as the other base units).
- models/ir_actions_report/ir_actions_report.rs: `IrActionsReport` — all 16 fields of the
  Python class (`binding_type` redeclared with only the default; the selection list stays
  `ir.actions.actions`'s through the parameter-by-parameter field merge), `_allow_sudo_commands(false)`
  on the meta, and all 40 methods of the Python file in declaration order:
  computes/onchanges (`_compute_linked_view_ids`, `_compute_model_id`, `_onchange_model_id`,
  `_onchange_name`), `_search_model_id`, `_get_readable_fields`, `associated_view`,
  `create_action`, `unlink_action`, `retrieve_attachment`, `get_pdf_engine_state`,
  `get_paperformat`, `get_paperformat_by_xmlid`, `_get_layout`, `_get_report_url`,
  `_prepare_html`, `_get_report_from_name`, `_get_report`, `barcode`,
  `get_available_barcode_masks`, `_render_template`, `_handle_merge_pdfs_error`, `_merge_pdfs`,
  `_render_qweb_pdf_prepare_streams`, `_prepare_pdf_report_attachment_vals_list`,
  `_pre_render_qweb_pdf`, `_render_qweb_pdf`, `_render_qweb_text`, `_render_qweb_html`,
  `_get_rendering_context_model`, `_get_rendering_context`, `_get_pdf_engine`,
  `_run_image_engine`, `_run_pdf_engine`, `_run_pdf_engine_without_processing`, `_render`,
  `report_action`, `_action_configure_external_report_layout`, `get_valid_action_reports`,
  `_prepare_local_attachments`; plus free helpers (`barcode_options`, `merge_pdfs_streams`
  over `odoo_tools::pdf`, `eval_object_expr`, `CollectedStream`, `get_pdf_engine_of`,
  `report_url_of`, …). 23 tests (block_on-based; the unit crate has no async dev-dependency).
- models/ir_actions_report/report_paperformat.rs: the `PAPER_SIZES` table (31 entries,
  Python order), the `format` selection, all 19 fields with the Python defaults, `_check_format_or_page`
  (constrains) and `_compute_print_page_size` (compute), plus the pure `print_page_size`
  helper. 7 tests.
- models/ir_actions_report/report_layout.rs: `report.layout` fields (view_id, image, pdf,
  sequence, name) with `_order = 'sequence, id'`.

## Not ported (todo!() in code)
- `_search_model_id` negative operators — Python returns `NotImplemented` so the ORM retries
  with the positive operator; the port's search-method convention has no NotImplemented channel
  (ir_actions_report.py:100).
- `_get_report_url` with an explicit layout recordset argument — a recordset cannot cross the
  calling convention; the `None` default path is ported (ir_actions_report.py:194).
- `_prepare_html` body/header/footer renders — `ir.qweb._render` until the ir.qweb engine
  exists (ir_actions_report.py:239, 263, 270). The DOM extraction around them is ported.
- `barcode` mask application — mask functions cannot travel in `Value`; the base hook returns
  no mask (ir_actions_report.py:375).
- `_render_template` — renders through `ir.ui.view._render_template`, whose context needs
  callables (`time`, `context_timestamp`) and recordsets (`user`, `res_company`), until the
  ir.qweb engine exists (ir_actions_report.py:422).
- `_merge_pdfs` with a `handle_error` callback — functions cannot travel in `Value`; the
  no-callback path is ported (ir_actions_report.py:428).
- `_render_qweb_pdf_prepare_streams` image-attachment→pdf conversion — needs PIL
  (ir_actions_report.py:478).
- `_render_qweb_pdf_prepare_streams` outline-based pdf split — `odoo_tools::pdf::PdfReader`
  exposes no `/Outlines` trailer (ir_actions_report.py:582).
- `_pre_render_qweb_pdf` test-environment branch — `modules.module.current_test` is set by the
  test harness (unit modules-loading); `tools.config['test_enable']` is ported at the call site
  (ir_actions_report.py:671).

## Dropped (no Rust equivalent needed)
- `_allow_sudo_commands = False` — carried as `ModelMeta::allow_sudo_commands(false)`.
- ImageFile.LOAD_TRUNCATED_IMAGES, the `lru`/`frozendict` imports, `io.BytesIO` stream objects —
  streams are `Vec<u8>`; the barcode LRU(256) cap is folded into `cr.cache` keys (see Deviations).
- `typing.Literal`/`Sequence` annotations.

## Deviations from the Python behaviour
- `retrieve_attachment` / `_prepare_pdf_report_attachment_vals_list` evaluate the `attachment`
  expression with `safe_eval` binding `object` to a snapshot of the record's field values
  (`Value` cannot carry a recordset) and `time` to the safe_eval `time` module. Plain attribute
  expressions (`object.name`, `object.id`) behave like Python; calling methods on `object`
  is not available. This is also the mechanism the web controller's `print_report_name`
  evaluation needs (left as a todo there by unit web-ctl-dataset).
- `_get_report`: the `report_ref` recordset branch cannot arrive through the calling convention
  (id / report_name / xml_id are ported); other shapes raise the Python `ValueError` message.
- `_get_rendering_context_model` returns the model NAME (a model class is not a `Value`);
  `_get_rendering_context` binds `report` as a report reference (id/report_name/xml_id) and
  resolves it with `_get_report` (idempotent, sudoed) — Python passes recordsets.
  `data['is_html_empty'] = is_html_empty` (a function value) is dropped; `docs` is stored as
  the record ids instead of a recordset.
- `collected_streams` dict: keys are `(res_id | False)` and the attachment is carried by id
  (the Python dict carries the attachment recordset); `stream_to_ids` keys by stream index.
  `_merge_pdfs` returns the merged bytes instead of mutating the caller's `streams` list.
- `_prepare_html` parses the markup as strict XML (sxd-document via `odoo_tools::xml_utils`)
  instead of `lxml.html`; HTML leniency (unclosed tags, named entities) is not available.
- `barcode`: the rendered PNG is cached in `cr.cache` under a composite key (Python uses an
  LRU(256) object inside `cr.cache`); the Python `except (ValueError, AttributeError)` fallback
  around `createBarcodeDrawing` cannot be expressed until the drawing implementation reports
  errors (the odoo-tools barcode helper is itself a `todo!()`).
- `_prepare_local_attachments` takes attachment ids instead of recordsets and catches only
  `ValidationError` (the port has no distinct network-error variant).

## Dependencies added
- none (odoo, odoo-tools, odoo-orm, serde_json, chrono, regex come from the crate/unit list).

## For the integrator
- `_prepare_html` and `_render_template` must be finished when the ir.qweb engine lands:
  replace the three `ir.qweb._render` todos (ir_actions_report.py:239/263/270) and the
  `_render_template` todo (422) with engine calls; the rendering context needs a convention for
  recordset/callable values (`docs`, `user`, `res_company`, `time`, `context_timestamp`).
- `_pre_render_qweb_pdf` needs `modules.module.current_test` (unit modules-loading).
- `_render_qweb_pdf_prepare_streams` needs PDF outlines on `odoo_tools::pdf::PdfReader` for the
  multi-page split (582) and an image→pdf converter for image attachments (478).
- `_search_model_id` negative operators need a NotImplemented signal in the ORM's
  `determine_domain` convention.
- `_action_configure_external_report_layout` / `retrieve_attachment` / `create_action` /
  `_compute_model_id` / `_get_report_from_name` call `ir.actions.actions`, `ir.model`,
  `ir.attachment`, `res.users` dynamically — those models come from the sibling units.
- Tests bind `object` in report-expression safe_eval to a field snapshot; if the ORM later
  grows a recordset-compatible eval context, `eval_object_expr` should use it.
