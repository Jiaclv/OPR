# account-mdl-account_payment
- Crate: odoo-addon-account (`crates/addons/account`)
- Source: addons/account/models/account_payment.py (whole file, L1-1330); addons/account/models/account_payment_method.py (whole file, L1-166)
- Status: complete

## Ported
- `models/account_payment.rs` (entry): the shared dynamic-call helpers (`ids_of_value`,
  `rec_ids_value_of`, `ids_list_value_of`, `m2o_id_value`, `origin_id_of`, `ret_records`,
  `ret_value`, `into_value`, `into_recs`, `selection`), the `AccountMove` `_inherit`
  extension adding `payment_ids` (account_payment.py:1327), `defs()` listing the four
  classes in Python-file order, and the unit tests.
- `models/account_payment/model.rs`: the `AccountPayment` `ModelDef` — meta
  (`_name`/`_inherit=['mail.thread.main.attachment','mail.activity.mixin']`/
  `_description`/`_order="date desc, name desc"`/`_check_company_auto`/
  `_check_amount_not_negative` constraint), all 51 fields in Python order (incl. the
  `date` default closure calling `fields_temporal::date_context_today`, the explicit
  `index=False` of `journal_id`, the related selections written out) and all 68 methods
  registered with their decorators; tests for the field list, the method list, the
  decorators and the compute dependencies.
- `models/account_payment/helpers.rs`: the HELPERS section (L242-445) —
  `_get_valid_payment_account_types`, `_seek_for_lines` (typed `seek_for_lines_impl` +
  registered ids form), `_get_valid_liquidity_accounts`, `_valid_payment_states`,
  `_get_aml_default_display_name_list`, `_prepare_move_withholding_lines`,
  `_prepare_move_liquidity_lines`, `_prepare_move_counterpart_lines`,
  `_prepare_move_lines_per_type`, `_prepare_move_line_default_vals` (typed `*_impl`
  bodies; the per-type dict is a `Value::Object`), the `_convert`/`is_zero` currency
  shorthands, `sum_of`, and the body of `_fetch_duplicate_reference` (the raw SQL kept
  verbatim; the `VALUES (...)` injection table built with `SQL::format` +
  `SQL::identifier`, the named placeholders spliced positionally).
- `models/account_payment/compute.rs`: the COMPUTE section (L447-923) —
  `_compute_name`, `_compute_commercial_partner_id`, `_compute_journal_id` (the
  `property_*_payment_method_line_id` lookup and the journal search),
  `_compute_company_id` (`_accessible_branches()[:1]`), `_compute_state` (with
  `add_to_compute` of `is_matched`), `_compute_reconciliation_status`,
  `_compute_transaction_uuid`, `_get_method_codes_using_bank_account`,
  `_get_method_codes_needing_bank_account`, `action_open_business_doc`,
  `_compute_show_require_partner_bank`, `_compute_amount_company_currency_signed`,
  `_compute_amount_signed`, `_compute_available_partner_bank_ids`,
  `_compute_partner_bank_id`, `_compute_return_partner_bank_id`,
  `_compute_payment_method_line_id`, `_compute_payment_method_line_fields`,
  `_compute_available_journal_ids`, `_get_payment_method_codes_to_exclude`,
  `_compute_currency_id`, `_compute_outstanding_account_id`,
  `_compute_destination_account_id`, `_compute_qr_code` (the QR template text kept
  verbatim), `_compute_stat_buttons_from_reconciliation` (both SQL queries verbatim,
  `dictfetchall` + `execute_query`), `_compute_payment_receipt_title` (`env._` →
  `env().translate`), `_compute_duplicate_payment_ids`, `_compute_alerts`,
  `_search_reconciled_invoice_ids`, `_fetch_duplicate_reference`.
- `models/account_payment/crud.rs`: the LOW-LEVEL section (L964-1065) — `create`
  (`@api.model_create_multi`, the three popped hack keys, super create, the
  `accounting_installed` outstanding-account default, `_generate_journal_entry`, the
  move_id-related propagation), `_get_outstanding_account` (`account.chart.template.ref`
  fallback on `transfer_account_id`), `write` (journal entry generation +
  `_synchronize_to_moves(set(vals.keys()))`), `unlink` (button_draft on posted moves,
  move unlink, `add_to_compute` of `payment_state`), `copy_data` (the two default keys,
  existing entries win), `_message_mail_after_hook`; the SYNCHRONIZATION section
  (L1067-1190) — `_synchronize_to_moves` (the `zip_longest` update/create/delete
  commands as `Value::Tuple`s), `_get_trigger_fields_to_synchronize`,
  `_generate_journal_entry` (the len==1 assert), `_generate_move_vals`,
  `_get_payment_receipt_report_values`.
- `models/account_payment/actions.rs`: `_inverse_memo`, `_check_payment_method_line_id`,
  `_check_move_id`, `_compute_display_name`, and the BUSINESS methods —
  `mark_as_sent`, `unmark_as_sent`, `action_post`, `action_validate`, `action_reject`,
  `action_cancel`, `action_print_receipt`, `button_request_cancel`, `action_draft`,
  `button_open_invoices`, `button_open_bills`, `button_open_statement_lines`,
  `button_open_journal_entry`.
- `models/account_payment/payment_method.rs`: the two classes of
  account_payment_method.py — `AccountPaymentMethod` (`create` @model_create_multi +
  `_auto_link_payment_methods`, `_get_payment_method_domain` returning the legacy
  domain list, `_get_payment_method_information`, `_get_sdd_payment_method_code`,
  `unlink` deleting the method lines first) and `AccountPaymentMethodLine` (fields,
  `_check_company_domain = models.check_company_domain_parent_of` registered as a
  method calling `models_company::check_company_domain_parent_of`,
  `_compute_display_name` with the `hide_payment_journal_id` super delegation,
  `_compute_name`, `_ensure_unique_name_for_journal`, `unlink` keeping the used lines);
  tests for `_get_payment_method_information`, the domain of `manual`/empty code, and
  both metas.

## Not ported (todo!() in code)
- (none — every symbol of both Python files has a ported body)

## Dropped (no Rust equivalent needed)
- `_explanation` (account_payment.py:11) — no `ModelMeta` slot; kept in the module doc
  of `model.rs`.
- `tracking=True` on `date`, `state`, `partner_bank_id`, `payment_type`, `partner_type`,
  `memo`, `payment_reference`, `partner_id`, `payment_method_id`, `amount_signed`
  — belongs to the mail.track.mixin machinery; no `FieldDef` parameter (commented at
  each field, as the committed account units do).
- `_journal_id_company_id_idx = models.Index("(journal_id, company_id)")` and
  `_unmatched_idx = models.Index("(journal_id, company_id) WHERE is_matched IS NOT
  TRUE")` (account_payment.py:239-240) — `ModelDef` carries no class-level `models.Index`
  objects (same gap as the other units).
- `from odoo.fields import Domain` → `odoo_orm::domains::Domain` (`Domain.TRUE` →
  `Domain::true_()`, `&=`/`|` → `and_`/`or_`).

## Deviations from the Python behaviour
- `_seek_for_lines` returns a tuple of recordsets in Python; the registered dynamic-call
  form returns the ids of the three recordsets (`False` when empty, the RPC convention);
  the typed `seek_for_lines_impl` keeps the recordset shapes for the callers inside the
  unit.
- `_search_reconciled_invoice_ids` returns `NotImplemented` in Python when the operator
  is not `'in'`/`'='` (the search machinery then raises); the port raises an internal
  error at the same point.
- `_fetch_duplicate_reference` returns `{payment_id: recordset}` in Python; the
  registered form returns `{payment_id: [ids]}` and the typed
  `fetch_duplicate_reference_impl` returns `Vec<(i64, Records)>` (a `Records` cannot be
  stored in a `Value`).
- `_auto_link_payment_methods` receives its recordset argument as ids through the
  dynamic call and browses it back.
- `_get_payment_method_domain` returns an `odoo.fields.Domain` object in Python; the
  dynamic-call form carries the legacy (polish notation) domain list. Python checks
  `if not code:` on the raw argument — the port checks `Value::is_truthy` (so `False`
  as code gives `Domain.TRUE`, like Python).
- The internal calls to hookable methods (`_prepare_move_withholding_lines`,
  `_prepare_move_liquidity_lines`, `_prepare_move_counterpart_lines`,
  `_get_valid_payment_account_types`, `_get_valid_liquidity_accounts`,
  `_get_aml_default_display_name_list`, `_get_payment_method_codes_to_exclude`,
  `_get_trigger_fields_to_synchronize`, `_prepare_move_lines_per_type`,
  `_prepare_move_line_default_vals`, `_get_outstanding_account`,
  `_generate_journal_entry`) go through `recs.call` so a subclass override behaves as
  in Python.
- `copy_data`: Python re-spreads `**(vals or {})` after the two default keys; the port
  uses `entry(..).or_insert(..)`, which gives the same result (existing entries win).
- Methods whose Python result contains recordsets in tuples/dicts
  (`_seek_for_lines`, `_fetch_duplicate_reference`, `_auto_link_payment_methods`) carry
  ids in their dynamic-call form, per the RPC convention (contract §13/§14).

## Dependencies added
- (none — everything used is already in the crate/unit manifest: odoo, odoo-tools,
  chrono; `std::collections::HashMap`/`Vec` instead of `indexmap`, which the unit
  manifest does not carry)

## For the integrator
- `ACCOUNT_TYPE_SELECTION` (model.rs) is transcribed from the `account_account.rs`
  `ACCOUNT_TYPES` constant (unit account-mdl-account_account) for the related field
  `outstanding_account_type`; replace it with the account_account constant once the
  units are integrated (the related-selection copy is also missing from the registry's
  field setup).
- `ModelMeta` has no slot for class-level `models.Index`: `_journal_id_company_id_idx`
  and `_unmatched_idx` (account_payment.py:239-240) are not registered anywhere yet;
  same for `_explanation`.
- `date` field default is a `MethodSpec::Default` closure calling
  `odoo_orm::fields_temporal::date_context_today` — the port of
  `default=fields.Date.context_today`.
- Super calls whose base implementation lives in another addon/unit:
  `create`/`write`/`unlink`/`copy_data` (BaseModel, orm-crud), `_compute_display_name`
  (BaseModel, orm-read), `_message_mail_after_hook` (mail.thread, mail addon not yet
  ported), `unlink` of both payment-method classes (BaseModel).
- Dynamic calls into other units' models (must exist at integration):
  `account.move._get_invoice_in_payment_state`, `.get_sale_types`, `.is_sale_document`,
  `.is_purchase_document`, `.is_invoice`, `.button_draft`, `.button_cancel`,
  `.button_request_cancel`, `.action_post`, and its `payment_state` field compute;
  `account.journal._check_company_domain`, `._get_available_payment_method_lines`;
  `account.account._check_company_domain`; `account.chart.template.ref`;
  `account.payment.method.line._check_payment_method_line_ids_multiplicity`;
  `res.company._accessible_branches` (+ the `parent_ids`/`transfer_account_id`/
  `root_id`/`bank_account_id`/`need_cancel_request` fields);
  `res.partner.commercial_partner_id`/`bank_ids`/`property_*` fields;
  `ir.sequence.next_by_code`; `ir.actions.report.report_action` (on the
  `account.action_report_payment_receipt` record);
  `res.partner.bank.build_qr_code_base64`/`allow_out_payment`;
  `res.currency._convert`/`is_zero`; `mail.message.attachment_ids`;
  `account.partial.reconcile` flush; `ir.attachment` (comodel of `attachment_ids`);
  `ir.config_parameter` is not used by this file.
- `search_fetch` was not needed (no use in this file); `search`/`search_count` calls
  follow the committed shim signatures.
