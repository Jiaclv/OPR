# account-mdl-account_move_2
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: addons/account/models/account_move.py L81-1581 (`class AccountMove`, defining part)
- Status: complete

## Ported
- `src/models/account_move_2.rs`: entry file — module wiring, local transcription of
  `PAYMENT_STATE_SELECTION` / `REVIEW_STATE_SELECTION` (account_move.py:51-65, owned by unit
  account-mdl-account_move), `CLASS_INDEXES` + `UNIQUE_NAME_INDEX_MESSAGE` (the
  `models.Index` / `models.UniqueIndex` class attributes of account_move.py:824-836, kept as
  data), `defs()`.
- `src/models/account_move_2/model.rs`: the defining `ModelDef` of `AccountMove` —
  `ModelMeta::new("account.move")` with `_inherit`, `_description`, `_order`,
  `_check_company_auto`, the `_check_document_tax_mode_set` SQL constraint; all 151 fields
  (Python L118-822) in file order; registration of the 58 methods whose `def` is in
  L81-1581 plus `_selection_qr_code_method` (the `selection=` lambda of `qr_code_method`,
  account_move.py:504) and the `compute=` lambda of `invoice_pdf_report_id` as a
  `MethodSpec::Closure` (account_move.py:762).
- `src/models/account_move_2/helpers.rs`: `ids_of_value` / `rec_ids_value` / `call_value` /
  `call_recs` (recordset ⇄ ids through dynamic calls), `sanitize_reference`
  (`re.sub('[^a-zA-Z0-9]', '', ...)`), `static_selection_of`.
- `src/models/account_move_2/compute_sequence.rs`: `_compute_qr_code_method`,
  `_compute_invoice_default_sale_person`, `_compute_is_being_sent`,
  `_compute_move_sent_values`, `_compute_payment_reference`,
  `_compute_sanitize_payment_reference`, `_get_accounting_date_source`, `_compute_date`,
  `_compute_auto_post_until`, `_compute_hide_post_button`, `_compute_company_id`,
  `_compute_journal_id`, `_get_valid_journal_types`, `_search_default_journal`,
  `_compute_is_storno`, `_compute_suitable_journal_ids`, `_compute_name`,
  `_compute_name_placeholder` (with the Python `str.format` helper `py_str_format`),
  `_compute_highest_name`, `_compute_made_sequence_gap`, `_compute_type_name`,
  `_compute_secured` (account_move.py:848-1053) + unit tests.
- `src/models/account_move_2/compute_invoice.rs`: `_search_secured`,
  `_compute_always_tax_exigible`, `_compute_commercial_partner_id`,
  `_compute_partner_shipping_id`, `_compute_fiscal_position_id`, `_compute_partner_bank_id`,
  `_compute_invoice_payment_term_id`, `_compute_invoice_date_due`, `_compute_delivery_date`,
  `_compute_show_delivery_date`, `_compute_taxable_supply_date`,
  `_compute_show_taxable_supply_date`, `_compute_taxable_supply_date_placeholder`,
  `_compute_currency_id`, `_get_invoice_currency_rate_date`, `_get_default_currency_rate_date`,
  `_get_expected_currency_rate_at`, `_compute_expected_currency_rate`,
  `_compute_invoice_currency_rate`, `_compute_direction_sign` (account_move.py:1055-1203).
- `src/models/account_move_2/compute_amounts.rs`: `_compute_amount`, `_compute_payment_state`
  (with the `SQL` reconciliation queries through `env.execute_query_dict`),
  `_compute_status_in_payment`, `_compute_payment_count`, `_compute_adjusting_entries_count`,
  `_compute_adjusting_entry_origin_moves_count`, `_compute_adjusting_entry_origin_label`,
  `_compute_needed_terms`, `_compute_show_journal` (account_move.py:1212-1500).
- `src/models/account_move_2/compute_widgets.rs`: `_compute_reversal_move_count`,
  `_compute_payments_widget_to_reconcile_info`, `_compute_invoice_has_outstanding`,
  `_compute_preferred_payment_method_line_id` (account_move.py:1501-1581).
- `src/models/account_move_2/sql_computes.rs`: `_compute_sql_move_sent_values`,
  `_compute_sql_sanitize_payment_reference`, `_compute_sql_status_in_payment`
  (account_move.py:879-901, 1386-1394).
- `src/models/account_move_2/tests.rs`: meta / defs / field-order / method-order /
  selection-constant / class-index tests (no database needed).

No `todo!()` in this unit: every call to a method defined in another line range or another
addon goes through the dynamic dispatch (`recs.call(...)` / `recs.model(...).call(...)`),
as the porting brief allows.

## Not ported (todo!() in code)
- (none)

## Dropped (no Rust equivalent needed)
- The five `@property` overrides `_sequence_monthly_regex` / `_sequence_yearly_regex` /
  `_sequence_year_range_regex` / `_sequence_fixed_regex` /
  `_sequence_year_range_monthly_regex` (account_move.py:93-111): properties, not `def`s —
  they return `journal_id.sequence_override_regex or super()._sequence_*_regex` and are
  consumed by the sequence.mixin machinery (`account/models/sequence_mixin.py`); they must
  be ported together with that mixin's unit.
- (reconnected 2026-12-22 by the lead) `tracking=True` on `name`, `ref`, `date`, `state`, `move_type`, `partner_id`,
  `partner_bank_id`, `payment_reference`, `currency_id`, `amount_untaxed`, `payment_state`,
  `review_state`, `invoice_source_email`, `invoice_user_id`, `invoice_origin` is carried by
  `FieldDef::tracking(true)`.
- `change_default=True` on `move_type` / `partner_id`: no `FieldDef` parameter.

## Deviations from the Python behaviour
- `py_str_format` implements Python `str.format(**values)` only for the shapes
  sequence.mixin generates (`{name}` and the zero-padded `{name:0{length}d}` specs);
  any other spec raises an internal error instead of failing silently.
- The three `compute_sql` methods receive their table as a token (`TableSQL::from_token`,
  wired 2026-12-22 by the lead on the ORM's `FieldDef::compute_sql`), read the columns
  through `TableSQL::get_field_sql` and return the `[sql, params]` pair of the built SQL
  (`SQL::format` inlines its literal arguments, so `params` is empty and the named
  placeholders of `_compute_sql_sanitize_payment_reference` are positional — same rendered SQL).
- `_search_secured` returns Python's `NotImplemented` as `OdooError::internal` (same
  convention as `base-res-partner` for `_search_display_name`).
- Selection labels (`_compute_type_name`, `_compute_adjusting_entry_origin_label` and the
  selection values of `qr_code_method`) are kept as their English source text — the port
  has no translation layer on field selections.
- `_compute_made_sequence_gap` keeps the deprecated no-op body (`pass`); the
  `@deprecated` decorator has no `MethodFlags` equivalent (a comment marks the spot).
- `_compute_needed_terms` keys the term map by the canonical JSON of the `frozendict`
  key (same content equality; deterministic because the key dicts are built in a fixed
  order).
- `_compute_payment_state` evaluates both `matched_payment_ids.filtered(...)` chains
  eagerly in the else-branch where Python's `elif` would evaluate them lazily — same
  result, one extra query per invoice in some branches.
- Related `Selection` fields (`company_price_include`,
  `tax_calculation_rounding_method`) are declared with an empty static selection; the
  real selection must be copied from the related field during field setup, like Python.

## Dependencies added
- (none — `odoo`, `odoo-tools`, `chrono`, `regex` were already available; no new crates)

## For the integrator
- Replace the local transcription of `PAYMENT_STATE_SELECTION` /
  `REVIEW_STATE_SELECTION` in `account_move_2.rs` with the `pub` items of unit
  account-mdl-account_move (`account_move.rs`).
- (done 2026-12-22) The class-level indexes of account_move.py:824-836 are table objects
  of the model (`ModelMeta::index`, built from `CLASS_INDEXES` with the names without
  their leading underscore; the `_unique_name` message is `UNIQUE_NAME_INDEX_MESSAGE`).
- (partly done 2026-12-22) ModelMeta carries `_explanation` and `_rec_names_search` now;
  still without a slot: `_mail_post_access = 'read'`, `_sequence_index = "journal_id"`,
  `_mailing_enabled = True` (mail / sequence mixin class attributes, documented in the
  header of `model.rs`) — add them when those mixins are ported.
- The compute/inverse/search attributes of fields whose methods belong to units
  account-mdl-account_move_3..7 (`_inverse_*`, `_compute_tax_totals`,
  `_compute_payments_widget_reconciled_info`, `_compute_reconciled_payment_ids`,
  `_search_reconciled_payment_ids`, `_compute_next_payment_date`, ...) resolve at
  runtime through the composed class; those units must register the methods on
  `account.move` via `ModelMeta::extending(&["account.move"])`.
- Dynamic calls this unit makes into other units/addons (all runtime, nothing to change
  if those units port the same methods): `is_invoice`, `is_sale_document`,
  `is_purchase_document`, `is_refund`, `is_inbound`, `is_outbound`, `_affect_tax_report`,
  `_get_accounting_date`, `_get_invoice_computed_reference`, `_inverse_payment_reference`,
  `_inverse_name`, `_get_suitable_journal_ids`, `_get_invoice_in_payment_state`,
  `_collect_tax_cash_basis_values`, `_get_rounded_base_and_tax_lines`,
  `_check_company_domain`, `address_get`, `_get_fiscal_position`, `_get_conversion_rate`,
  `is_zero`, `_convert`, `_is_internal`, `_build_no_journal_error_msg`, `flush_model`,
  and the sequence.mixin methods `_sequence_matches_date`, `_set_next_sequence`,
  `_get_last_sequence`, `_get_next_sequence_format`; plus
  `res.partner.bank.get_available_qr_methods_in_sequence` and
  `account.tax._add_accounting_data_in_base_lines_tax_details` / `_prepare_tax_lines`,
  `account.payment.term._compute_terms`.
## Integration pass (account-integration, 2026-12-23)
- `PAYMENT_STATE_SELECTION` / `REVIEW_STATE_SELECTION` re-exported from
  `crate::models::account_move` (the local transcriptions are gone).
