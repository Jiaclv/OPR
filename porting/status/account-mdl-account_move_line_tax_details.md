# account-mdl-account_move_line_tax_details
- Crate: odoo-addon-account (`crates/addons/account`)
- Source: addons/account/models/account_move_line_tax_details.py (whole file, L1-231);
  addons/account/models/account_move_send.py (whole file, L1-925)
- Status: complete

## Ported
- `models/account_move_line_tax_details.rs`: the entry file — the two `ModelDef`s
  (`AccountMoveLine`, the pure `_inherit = 'account.move.line'` extension of
  `account_move_line_tax_details.py`, and `AccountMoveSend`, the abstract
  `account.move.send` model with all 50 methods registered with their
  decorators — every one `@api.model` except `_check_sending_data`, which has no
  decorator in the Python source) and `defs()`.
- `models/account_move_line_tax_details/tax_details.rs`: the whole
  `account_move_line_tax_details.py` — `_get_extra_query_base_tax_line_mapping`
  (TO OVERRIDE base), `_get_query_tax_details_aml_fields` (the 14-field tuple),
  `_get_query_tax_details` (the full CTE query transcribed verbatim:
  filtered_aml / base_lines / tax_lines / tax_data / aggregated, with the
  `aml_fields_select` `ANY_VALUE(...)` terms, the JOIN/LEFT JOIN switch and the
  8 placeholders spliced in the text order) and
  `_get_query_tax_details_from_domain` (typed `_search` + splice); tests for
  the field tuple, the spliced parts, the JOIN switch, the sql_tuple wire forms
  and the query-token round trip.
- `models/account_move_line_tax_details/shared.rs`: the dynamic-call shorthands
  (`ids_of_value`, `rec_ids_value`, `ids_value_list`, `m2o_id_value`,
  `origin_id_of`, `call_value`, `call_optional_value`, `call_recs`, `call_ids`,
  `ret_value`, `browse_arg`), `LOGGER_NAME`, the `MovesData` stand-in for the
  Python dicts keyed by `account.move` recordsets, `IntGroups` (the
  `defaultdict(list)` stand-in) and `value_list_contains`; tests.
- `models/account_move_line_tax_details/defaults.rs`: DEFAULTS section
  (L23-115) — `_get_default_sending_methods`, `_get_all_extra_edis` (TO
  OVERRIDE, empty dict), `_get_default_extra_edis`,
  `_get_default_invoice_edi_format`, `_get_default_pdf_report_id` (partner →
  journal → `account.account_invoices` → UserError), `_get_default_mail_template_id`,
  `_get_default_sending_settings` (the `get_setting(key, from_cron,
  default_value)` closure with the `move.sending_data` from_cron lookups, the
  dict insertion order and the `'email'` block and attachments-widget branch),
  `_get_applicable_sending_methods`; tests.
- `models/account_move_line_tax_details/alerts.rs`: `_get_alerts` (archived
  send-cron warning with `has_access('write')` gating and
  `_get_records_action`, the missing-email alert with the batch/single split);
  tests.
- `models/account_move_line_tax_details/mail.rs`: MAIL section (L168-233) —
  `_get_mail_default_field_value_from_template` (`_render_field` indexed by
  `move._origin.id`), `_get_default_mail_lang`, `_get_default_mail_body`
  (with `options={'post_process': True}`), `_get_default_mail_subject`,
  `_get_default_mail_partner_ids` (use_default_to recipients, template
  email_cc/email_to, `_partner_find_from_emails_single`, `_parse_partner_list_ids`,
  `filtered('email')` unless the context allows partners without mail) — and the
  ATTACHMENTS section (L235-330) — `_get_default_mail_attachments_widget`,
  `_get_placeholder_mail_attachments_data`,
  `_get_placeholder_mail_template_dynamic_attachments_data`,
  `_get_invoice_extra_attachments`, `_get_invoice_extra_attachments_data`,
  `_get_mail_template_attachments_data`; tests.
- `models/account_move_line_tax_details/helpers.rs`: HELPERS + base SENDING
  METHODS (L332-407) — `_raise_danger_alerts`, `_check_move_constraints`,
  `_get_move_constraints`, `_check_invoice_report`, `_format_error_text`,
  `_format_error_html` (the markupsafe `Markup` behavior:
  interpolated values escaped, the `<ul><li>` markup kept),
  `_display_attachments_widget`, `_is_applicable_to_company` (TO OVERRIDE,
  True), `_is_applicable_to_move`; tests.
- `models/account_move_line_tax_details/documents.rs`: the document generation
  and sending sections (L409-815) — the before/after render hooks (TO
  OVERRIDE), `_prepare_invoice_pdf_report` (grouping by (pdf_report, company),
  `_pre_render_qweb_pdf`, `_get_splitted_report`, the ValidationError on the
  unidentified PDF), `_prepare_invoice_proforma_pdf_report`,
  `_link_invoice_documents` (sudo attachment create, `message_main_attachment_id`,
  `invalidate_recordset`, `is_move_sent`), `_hook_if_errors`,
  `_hook_if_success` (`_send_mails`, `_send_notifications_to_partners`, the
  `_notify_invoice_subscribers` try/except with `_logger.exception`),
  `_send_notifications_to_partners` (the `_bus_send` payloads), `_send_mail`
  (the message_post context and fixed kwargs, the
  `UPDATE ir_attachment SET res_id = NULL WHERE id IN %s` statement, the
  attachment re-write), `_get_mail_layout`, `_get_mail_params` (OrderedSet,
  to_exclude, `int(id)` ValueError skips, mail_attachments tuples),
  `_generate_dynamic_reports`, `_send_mails` (proforma attachments, author
  sync through `_message_compute_author`, `type_name` in the mail lang),
  `_can_commit`, both `_call_web_service_*` hooks (TO OVERRIDE),
  `_generate_invoice_documents` (blocking_error/error_but_continue, web-service
  subsets, the `account.pdf_generation_batch` batches with the
  `len > int(batch_size)` off-by-one of the Python, fallback error cleanup) and
  `_generate_invoice_fallback_documents`.
- `models/account_move_line_tax_details/generate.rs`: the entry points
  (L817-925) — `_check_sending_data` (with the
  `res.partner._fields['invoice_sending_method'].selection` assertion),
  `_generate_and_send_invoices_post_commit` (flags `sending_data` on the moves
  lacking it), `_generate_and_send_pending_invoices` (the `@after_commit`
  decorator of `account/tools/after_commit.py` ported into the registered
  body: postcommit callback, new registry cursor, records rebound with
  `with_env`, commit on success, errors logged not raised) and
  `_generate_and_send_invoices` (moves_data building, the from_cron
  moves-without-sending-method, error handling, fallback, success hooks, the
  `sending_data = False` update keeping the retry cases, and the returned
  attachment recordset).
- `models/account_move_line_tax_details/tests.rs`: the fixture registry
  (null-cursor env, `ir.default`/`ir.model.data`/`ir.actions.report` stand-ins,
  the base method bundles) and 14 tests — meta/method tables, MovesData
  semantics, the helpers, the error formatting, the sending-settings shape and
  custom-settings precedence, the applicability filters, the
  sending-method assertion and the post-commit scheduling.

## Not ported (todo!() in code)
- (none — every symbol of the two Python files has a ported body)

## Dropped (no Rust equivalent needed)
- `_logger = logging.getLogger(__name__)` — ported as
  `odoo::logging::Logger::new(LOGGER_NAME)` with
  `LOGGER_NAME = "odoo.addons.account.models.account_move_send"`.
- `markupsafe.Markup` — `_format_error_html` returns a plain `String` built with
  the markupsafe escaping rules (`odoo_tools::misc::html_escape`,
  `&#34;`/`&#39;` for the quotes).
- `OrderedSet` (odoo.tools) — `Vec<i64>` with a contains check (insertion
  order, first occurrence kept) and `Vec<String>` for `to_exclude`.
- `defaultdict(list)` — the `IntGroups` (`Vec<(i64, Vec<Value>)>`) stand-in.
- `from odoo import _, ...` / `self.env._` — the English messages, no
  translation calls.
- `@api.model` decorators — the `Method::new(..).model()` flags.
- `from odoo.addons.account.tools import after_commit` — the decorator
  semantics are ported into `_generate_and_send_pending_invoices` (postcommit
  callback through `cr.postcommit.add`, new cursor through
  `registry.cursor(false)`, `with_env` rebinding, commit on clean exit, errors
  logged).

## Deviations from the Python behaviour
- The `moves_data` / `invoices_data` dicts (keys are `account.move` recordsets)
  travel through dynamic calls as the list of `(move_ids, vals)` pairs built by
  `MovesData::to_value` (see `shared.rs`). In-unit callers use the typed
  `MovesData`; keys match on (model name, ids), like Python's recordset
  equality — `moves_data[move]` finds the `move.sudo()` key of
  `_generate_and_send_invoices`.
- The registered forms of the mutating methods (`_prepare_invoice_pdf_report`,
  `_prepare_invoice_proforma_pdf_report`, `_generate_invoice_documents`,
  `_generate_invoice_fallback_documents`, `_generate_dynamic_reports`) return
  the updated dict instead of `None` (Python mutates the caller's dicts in
  place, which a `Value` boundary cannot carry); the in-unit callers read the
  updated value back and merge it. Non-mutating hooks (`_hook_if_errors`,
  `_hook_if_success`, `_send_mails`, `_link_invoice_documents`, the web-service
  and before/after-render hooks) keep `None`; a *TO OVERRIDE* replacement sees
  the dict as a snapshot.
- `_get_query_tax_details` takes `domain_query` as a query token
  (`query.to_token()` / `Query::from_token`) — Python passes the `Query`
  object; the SQL results travel as their `sql_tuple` `[code, [params]]`.
- `_get_extra_query_base_tax_line_mapping` (TO OVERRIDE) returns its SQL as the
  `sql_tuple` `[code, [params]]`; an override that adds real SQL must return
  that form.
- `_get_default_extra_edis`: the `edi_vals['is_applicable']` callables of the
  `_get_all_extra_edis` dicts cannot travel through a dynamic call — an
  override exposes `is_applicable` as the *name* of an `account.move.send`
  method taking `(move)`; the port calls it through `recs.call`.
- `_can_commit` reads only `tools.config['test_enable']`: the
  `modules.module.current_test` seam lives in the odoo-modules/odoo-tests
  crates above this addon and is not visible here (production behaviour
  identical: both flags false ⇒ True; inside the port's test harness the
  `test_enable` flag is what matters).
- `_generate_and_send_invoices` keys `moves_data` by `move` instead of
  `move.sudo()` (indistinguishable under Python's recordset equality).
- `email_add_signature`/`mail_template` truthiness uses `is_empty()`; the
  falsy empty recordset behaves like Python's.
- Python `None` vs `False` in dict values: the port keeps `None` as
  `Value::Null` where the source reads it back (`mail_body`, `mail_subject`,
  `mail_lang`, `reply_to`, the alert actions); the vals-style m2o ids
  (`mail_server_id`, `pdf_report`, ...) use the `False` convention of the
  create/write vals.
- `_send_mail` inserts the fixed kwargs over the caller's `**kwargs` — Python
  would raise `TypeError` on a duplicate key (e.g. a caller-passed
  `message_type` is silently ignored instead).
- `mail_server_id` of an empty template is sent as `False` (Python `None`).
- `_get_invoice_extra_attachments` present-but-falsy
  `proforma_pdf_attachment` in the success path concatenates an empty
  recordset where Python would raise `TypeError` (`attachments += False`).
- `_get_mail_params`: a move data without `mail_attachments_widget` raises the
  internal `TypeError` stand-in of Python's `None` iteration.
- `_check_move_constraints` on a move missing from `moves_data` raises the
  internal `KeyError` stand-in (`get_mut_or_err`), like Python.
- `account.move.line._search` is called through the ORM's inherent (typed)
  `_search`, which does not dispatch through the method chain — an override of
  `_search` registered by another unit would not be picked up here (the ORM's
  own `search` has the same limitation, noted by unit orm-orm-search).

## Dependencies added
- (none — everything used is already in the crate/unit manifest: odoo,
  odoo-tools, odoo-orm, chrono)

## For the integrator
- Nothing to change outside this unit's files. The send-wizard units
  (`wizard/account_move_send_wizard.rs`, the batch wizard) and the `account_move`
  cron caller (`_send_queue_to_cron`) should call the registered methods
  dynamically: `_generate_and_send_invoices(moves_ids, from_cron=...,
  allow_raising=..., allow_fallback_pdf=..., **custom_settings)` — recordset
  arguments as ids, `custom_settings['pdf_report']`/`['mail_template']` as ids
  — and read back the returned attachment recordset.
- The `_get_query_tax_details` dynamic form takes `domain_query` as
  `query.to_token()`; the returned SQL is the `[code, [params]]` sql_tuple to
  hand to `cr.execute_sql`.
- The overrides of `account.move.send` in the EDI/l10n units must follow the
  conventions above (moves_data pairs in / updated dict out for the mutating
  methods, `is_applicable` as a method name in the extra-EDI dicts, the
  sql_tuple form for `_get_extra_query_base_tax_line_mapping`).
- `Partner invoice_sending_method`'s selection is read through the registry
  (`res.partner._fields['invoice_sending_method']`), including the
  method-named selection form — no constant to maintain.
- The `@after_commit` scheduling registers on `cr.postcommit`; if the
  integration wants the same decorator for other account tools, it lives in
  `generate.rs` (`run_after_commit`), not in `account/tools`.
## Integration pass (account-integration, 2026-12-23)
- Nothing to change outside this unit: the send-wizard and the cron caller use
  the registered methods dynamically with the documented shapes.
