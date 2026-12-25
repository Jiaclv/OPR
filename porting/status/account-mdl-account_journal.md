# account-mdl-account_journal
- Crate: odoo_addon_account
- Source: account/models/account_journal.py (whole file, lines 1-1425)
- Status: complete

## Ported
- `models/account_journal.rs` (entry): `AccountJournalGroup` (`account.journal.group`), the
  shared dynamic-call helpers (`ids_of_value`, `rec_ids_value_of`, `into_value`, `into_recs`,
  `env_ref`, `urlencode`), `defs()`, unit tests.
- `models/account_journal/model.rs`: the `ModelDef` of `AccountJournal` — meta (`_name`,
  `_inherit` of portal.mixin/mail.alias.mixin.optional/mail.thread/mail.activity.mixin,
  `_order`, `_check_company_auto`, `_code_company_uniq`), all 50 fields in Python order, and
  the registration of all 60 methods with their decorators.
- `models/account_journal/defaults.rs`: `_default_inbound_payment_methods`,
  `_default_outbound_payment_methods`, `_get_bank_statements_available_sources`,
  `_default_invoice_reference_model`, `_get_default_account_domain`, `_default_company_id`
  (the `default=lambda` of `company_id`).
- `models/account_journal/compute.rs`: `_compute_has_invalid_statements`,
  `_compute_display_alias_fields`, `_compute_code`, `_compute_default_account_type`,
  `_compute_inbound_payment_method_line_ids`, `_compute_outbound_payment_method_line_ids`,
  `_compute_selected_payment_method_codes`, `_compute_suspense_account_id`,
  `_compute_accounting_date`, `_compute_show_fetch_in_einvoices_button`,
  `_compute_show_refresh_out_einvoices_status_button`, `_onchange_type`,
  `_compute_name_placeholder`, `_onchange_incoming_einvoice_notification_email`,
  `_compute_refund_sequence`, `_compute_payment_sequence`,
  `_compute_available_invoice_template_pdf_report_ids`,
  `_compute_display_invoice_template_pdf_report_id`, `_compute_display_name`.
- `models/account_journal/checks.rs`: `_check_bank_account`, `_check_company_consistency`,
  `_check_type_default_account_id_type`, `_check_auto_post_draft_entries`,
  `_check_incoming_einvoice_notification_email`.
- `models/account_journal/payment_information.rs`: `_get_journals_payment_method_information`,
  `_compute_available_payment_method_ids`, `_check_payment_method_line_ids_multiplicity`,
  `_assign_outstanding_account_to_payment_method_lines`, `_get_available_payment_method_lines`,
  `_is_payment_method_available`.
- `models/account_journal/crud.rs`: `unlink`, `copy_data`, `write`, `_alias_get_creation_values`,
  `_alias_prepare_alias_name`, `_ensure_unique_alias`, `_get_next_journal_default_code`,
  `_prepare_liquidity_account_vals`, `_prepare_credit_account_vals`, `_create_default_account`,
  `_fill_missing_values` (+ the `fill_missing_values_impl` body helper), `create`,
  `set_bank_account`, `_check_company_domain` (the
  `_check_company_domain = models.check_company_domain_parent_of` class attribute).
- `models/account_journal/methods.rs`: `action_configure_bank_journal`,
  `_create_document_from_attachment`, `create_document_from_attachment`,
  `_get_journal_bank_account_balance`, `_get_journal_inbound_outstanding_payment_accounts`,
  `_get_journal_outbound_outstanding_payment_accounts`, `_process_reference_for_sale_order`,
  `_get_journal_notification_unsubscribe_scope`, `_unsubscribe_invoice_notification_email`,
  `_notify_einvoices_received`, `button_unsubscribe_from_invoice_notifications`,
  `_notify_invoice_subscribers`, `button_fetch_in_einvoices`,
  `button_refresh_out_einvoices_status`, `message_new`.

## Not ported (todo!() in code)
- `_fill_missing_values`, the `purchase` branch — needs
  `ProductCategory._fields['property_account_expense_categ_id'].get_company_dependent_fallback()`
  (account_journal.py:1016; the field-object API is not ported yet, unit orm-fields-1/2).
- `_fill_missing_values`, the `sale` branch — same with
  `property_account_income_categ_id` (account_journal.py:1019).

## Dropped (no Rust equivalent needed)
- `_rec_names_search = ('name', 'code')` (account_journal.py:49) — `ModelMeta` has no
  `rec_names_search` attribute yet (integrator: add it to `ModelMeta` or map it onto
  `name_search` defaults).
- `_explanation = "Groups financial transactions..."` (account_journal.py:40) — no `ModelMeta`
  attribute; documentation only.

## Deviations from the Python behaviour
- Recordsets travel through dynamic calls as ids (contract §14): the recordset parameters of
  `_alias_prepare_alias_name(company)`, `_ensure_unique_alias(company)`,
  `_get_next_journal_default_code(company)`, `_prepare_*_account_vals(company)`,
  `_create_default_account(company)`, `_alias_prepare_alias_name` calls,
  `_assign_outstanding_account_to_payment_method_lines(payment_method_codes)`,
  `set_bank_account(partner/company)` and `_notify_einvoices_received(moves)` /
  `_notify_invoice_subscribers(invoice)` are ids and are re-browsed inside.
- `_get_journals_payment_method_information` returns `pay_methods` (and the per-id
  `payment_method` entries of `method_information_mapping`) as ids instead of recordsets;
  the callers re-browse them.
- `_fill_missing_values` mutates the caller's `vals` in Python; through a dynamic call the
  filled dict is returned instead (`create` mutates its own list through the
  `fill_missing_values_impl` helper, so the create path behaves like Python).
- `set_bank_account` passes `extra_create_vals['journal_id']` as the journal id (Python
  carries the recordset).
- `_create_default_account` passes `record` to `ir.model.data._update_xmlids` as ids.
- `_notify_invoice_subscribers` reads the hash secret itself from
  `ir.config_parameter.get_param('database.secret')` (Python's `hash_sign(env, ...)` reads it
  internally; `odoo_tools::misc::hash::hash_sign` takes the secret explicitly).
- `_check_company_consistency` groups with `Records::grouped_field` (aggregates per key, like
  `odoo.tools.groupby`).
- `_check_bank_account`'s `_check_type_default_account_id_type` / `write` / `unlink` map
  empty many2ones to `False` where Python reads `False` off an empty recordset.
- `write`'s `field_string` (the `restrict_mode_hash_table` error) is the untranslated field
  label (Python goes through `get_description`, which localizes).
- `_onchange_type` reads the four company accounts eagerly per journal instead of lazily in
  the if/elif chain (same result, no side effects).
- `message_new`'s `[Domain.FALSE]` default is the legacy leaf `[[0, '=', 1]]`.

## Dependencies added
- None (uses the crate's existing `odoo`, `odoo-tools`, `odoo-orm`, `regex`, `chrono`).

## For the integrator
- The two `todo!()`s of `_fill_missing_values` (see above) become a plain read of the
  company-dependent fallback once the ORM exposes
  `Field.get_company_dependent_fallback(records)`.
- Cross-unit dynamic calls used (all go through `recs.model(..).call(..)`, no static deps):
  `account.account` (`_check_company_domain`, `_search_new_account_code`, `_split_code_name`,
  `create`), `account.bank.statement`, `account.bank.statement.line`
  (`_import_bank_statement`), `account.chart.template` (`_get_account_parent_id`, `ref`),
  `account.move` (`_get_move_hash_domain`, `get_sale_types`, `get_purchase_types`,
  `_create_records_from_attachments`, `_autopost_bill`, `_get_available_invoice_template_pdf_report_ids`,
  `_build_no_journal_error_msg`, `search`), `account.payment.method`
  (`_get_payment_method_information`, `_get_payment_method_domain`), `account.payment.method.line`,
  `payment.provider` (`_check_company_domain`, `_get_code`), `res.company`
  (`setting_init_bank_account_action`), `res.partner.bank` (`_find_or_create_bank_account`,
  `_user_can_trust`), `mail.alias` (`_is_encodable`, `_sanitize_alias_name`), `mail.alias.domain`,
  `ir.attachment`, `ir.model` (`_get_id`), `ir.model.data` (`_update_xmlids`),
  `ir.config_parameter` (`get_param`), `mail.template`/`res.partner` (env.ref targets),
  `res.company` (`_check_company_domain` via `check_company_domain_parent_of`).
- If another unit's `mail.alias.mixin.optional._alias_get_creation_values` lands, the
  `cx.call_super` in `_alias_get_creation_values` picks it up automatically (it errors with
  "no super implementation" while the mixin is absent — expected outside full integration).
- `ModelMeta` gains `rec_names_search` if the integrator ports the attribute (see Dropped).
## Integration pass (account-integration, 2026-12-23)
- The two `todo!()`s of `_fill_missing_values` (account_journal.py:1016/1019) are
  now real calls: `Field.get_company_dependent_fallback` landed in odoo-orm, the
  port reads `product.category`'s `property_account_expense_categ_id` /
  `property_account_income_categ_id` fallback and `setdefault`s it.
