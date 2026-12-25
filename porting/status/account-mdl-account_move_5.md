# account-mdl-account_move_5
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: addons/account/models/account_move.py L4577-6054 (the methods of the
  single class `AccountMove`, `account.move`; the range declares no field)
- Status: complete

## Ported
- account_move_5.rs: the unit entry — a pure `_inherit = 'account.move'`
  extension; shared helpers (`ids_of_value`, `rec_ids_value`, `ids_value_list`,
  `call_value`, `call_recs`, `dumps_sorted_ascii`, `grouping_key`,
  `shorten_text`) and local transcriptions of `MAX_HASH_VERSION`,
  `TYPE_REVERSE_MAP` (→ `type_reverse_map`), `LOGGER_NAME`.
- account_move_5/model.rs: `ModelDef` (`ModelMeta::extending(&["account.move"])`)
  registering the 47 methods of the range in Python file order, with their
  `@api.model` / `@api.onchange` flags.
- account_move_5/quick_edit.rs: `_get_frequent_account_and_taxes`,
  `_get_quick_edit_suggestions`, `_quick_edit_mode_suggest_invoice_date`,
  `_onchange_quick_edit_total_amount`, `_onchange_quick_edit_line_ids`,
  `_check_total_amount` (+ the dynamic-dispatch helpers `is_sale_document`,
  `is_purchase_document`).
- account_move_5/hash.rs: `_get_integrity_hash_fields`,
  `_get_integrity_hash_fields_and_subfields`, `_get_move_hash_domain`,
  `_is_move_restricted`, `_hash_moves`, `_get_chain_info`,
  `_get_chains_to_hash`, `_calculate_hashes` (+ the `_getattrstring` helper).
- account_move_5/recurring.rs: `_apply_delta_recurring_entries`,
  `_copy_recurring_entries`, `_get_fields_to_copy_recurring_entries`.
- account_move_5/edi.rs: `_get_import_source_attachment`,
  `_should_store_import_source_attachment`, `_set_import_source_attachment`,
  `_extend_with_attachments`,
  `_create_records_from_attachments_default_create_values`,
  `_reason_cannot_decode_has_invoice_lines`,
  `_post_process_link_to_purchase_order`.
- account_move_5/taxes.rs: `_prepare_tax_lines_for_taxes_computation`,
  `_prepare_invoice_aggregated_taxes`,
  `_get_invoice_counterpart_amls_for_early_payment_discount_per_payment_term_line`,
  `_get_invoice_counterpart_amls_for_early_payment_discount`,
  `_affect_tax_report` (+ `inverse_tax_rep`, `set_command`, `round_currency`).
- account_move_5/display_name.rs: `_get_move_display_name`.
- account_move_5/reconciled.rs: `_get_reconciled_amls`,
  `_get_reconciled_payments`, `_get_reconciled_statement_lines`,
  `_get_reconciled_invoices`, `_get_all_reconciled_invoice_partials`,
  `_get_reconciled_invoices_partials`, `_get_payment_term_epd_info`,
  `_is_early_payment_discount_applied`,
  `_get_reconciled_invoices_partials_for_receipt`.
- account_move_5/reverse.rs: `_reverse_moves`, `_can_be_unlinked`,
  `_is_protected_by_audit_trail`, `_get_active_accrual_domain`,
  `_unlink_or_reverse`, `_get_lines_with_wrong_partner`.
- account_move_5/tests.rs: 20 tests (meta/registration tables, constant
  transcriptions, JSON/shorten helpers, and the pure-logic methods on a
  fixture registry: hash fields per hash_version, move-hash domain, recurring
  delta, quick-edit rounding of the Python docstring example, import-source
  attachment selection, accrual domain, decode reason).

## Not ported (todo!() in code)
- `_get_edi_creation` — `@contextmanager` method: the caller's with-body must
  run between the yield and the exit; the calling convention (contract §5)
  has no continuation-passing form (account_move.py:5122).
- `_disable_discount_precision` — same `@contextmanager` gap
  (account_move.py:5138).
- `_prepare_invoice_aggregated_taxes` — the four callable parameters
  (`filter_invl_to_apply`, `filter_tax_values_to_apply`,
  `grouping_key_generator`, `postfix_function`) have no `Value`
  representation; the no-callable path is implemented, passing any of them
  hits the todo! (account_move.py:5168).
- `aggregate_base_lines_tax_details` (local helper) — Python passes a grouping
  *callable* to `account.tax._aggregate_base_lines_tax_details`
  (account_move.py:5226 and account_move.py:5252); needs a grouping-function
  convention in unit account-mdl-account_tax_*.

## Dropped (no Rust equivalent needed)
- None. (The `_()` / `self.env._()` translations are kept as their English
  source text, per the porting guide.)

## Deviations from the Python behaviour
- Dicts keyed by records or by `frozendict`s are keyed by the canonical JSON
  of the value (sorted keys, `ensure_ascii`), like `Records::grouped` does:
  `_calculate_hashes` returns `{move_id: hash}`,
  `_get_invoice_counterpart_amls_for_early_payment_discount_per_payment_term_line`
  and its model-level twin key their per-line maps by the record/grouping JSON;
  `_prepare_invoice_aggregated_taxes` keys `tax_details_per_record` /
  `tax_details` the same way.
- `_get_chain_info` carries recordsets and sets as ids and lists
  (`last_move_hashed`, `moves`, `remaining_moves`, `warnings`); the early-stop
  form returns the search count (like Python).
- `_is_move_restricted` / `_prepare_tax_lines_for_taxes_computation` /
  `_is_early_payment_discount_applied` take recordset arguments as ids
  (contract §14); `_get_payment_term_epd_info` returns
  `[payment_term_line_ids, account_ids]`; `_get_reconciled_invoices_partials`
  returns `[[partial_id, amount, line_id], ...], [exchange_move_ids]`;
  `_get_all_reconciled_invoice_partials` rows carry `aml` / `currency` as ids;
  the receipt rows carry `currency_invoice` / `currency_payment` as ids.
- `_get_move_hash_domain` / `_get_active_accrual_domain` return the legacy
  list representation of their `Domain` (the shape the search APIs take).
- `_onchange_quick_edit_total_amount` assigns the new line's ids to the o2m
  field instead of `+=`-ing the recordset (contract §14); `_copy_recurring_entries`
  and the SQL of `_get_frequent_account_and_taxes` use positional `%s`
  placeholders where Python passed named ones.
- `format_date(self.env, self.date)` in `_get_move_display_name` formats with
  the default en_US `LangInfo` (the env lang resolution, `odoo.tools.misc.get_lang`,
  is a `todo!()` in odoo-tools).
- `_logger.exception(...)` call sites log through
  `odoo::logging::Logger::new(LOGGER_NAME).error(...)` with the error text in
  the message (Python logs the traceback).
- The `set()` of Python's `set()` built in `_get_chain_info` is an ordered
  list in insertion order (`gap`, `unreconciled`, `no_document`).

## Dependencies added
- `sha2` (workspace, `crates/addons/account/Cargo.toml` below the marker; added
  by the integrator 2026-12-22) for the `sha256_hex` helper of
  `_calculate_hashes` (account_move.py:4964). (`log` is reached through
  `odoo::logging::Logger`, no new dep.)

## For the integrator
- Point the local transcriptions back to the module constants of
  `account_move.rs`: `MAX_HASH_VERSION` → `account_move::MAX_HASH_VERSION`,
  `type_reverse_map` → `account_move::type_reverse_map`, `LOGGER_NAME` →
  `account_move::LOGGER_NAME`.
- (done 2026-12-22) `sha2` added and `sha256_hex` (account_move_5.rs)
  implemented with `sha2::Sha256`.
- `account.tax._aggregate_base_lines_tax_details` (unit account-mdl-account_tax_*)
  is called with a grouping function; once that unit defines a convention
  (e.g. a marker string or a callback registry), replace the
  `aggregate_base_lines_tax_details` helper in account_move_5/taxes.rs and
  remove the callable-parameter todo! of `_prepare_invoice_aggregated_taxes`
  (the l10n modules pass `grouping_key_generator`).
- `@contextmanager` methods (`_get_edi_creation`, `_disable_discount_precision`)
  need a continuation-passing convention in the calling contract; unit
  account-mdl-account_move_6 (`action_reload_imported_data`) and the purchase /
  l10n units call `_get_edi_creation`.
- The canonical JSON keying of grouping dicts (`dumps_sorted_ascii` /
  `grouping_key` in account_move_5.rs) must be reused by every unit that
  consumes or produces these shapes (`account.tax` aggregation results,
  `account.payment.register`, the bank reconciliation widgets).
## Integration pass (account-integration, 2026-12-23)
- `MAX_HASH_VERSION` / `LOGGER_NAME` / `type_reverse_map` re-exported from
  `account_move.rs`.
- `_get_edi_creation` / `_disable_discount_precision` gained the closure-taking
  `edi_creation_impl` / `disable_discount_precision_impl` (the registered bodies
  stay `todo!`); `_reset_fields_for_reload` (unit _6) runs through them.
- `aggregate_base_lines_tax_details` is wired onto unit account-mdl-account_tax_3's
  aggregation helpers: `Grouping::Global` for the total grouping
  (account_move.py:5226) and the new `Grouping::TaxDetails` for
  `tax_details_grouping_function` without a generator (account_move.py:5252).
- The four callable parameters of `_prepare_invoice_aggregated_taxes` stay
  `todo!` (contract Â§13 â€” the l10n callers pass lambdas).
