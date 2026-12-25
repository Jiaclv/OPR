# account-mdl-account_move_3
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: `addons/account/models/account_move.py` lines 1583-3076
- Status: partial (74 of 86 methods fully ported; 8 methods carry `todo!()` for cross-unit
  contextmanager/predicate dependencies, 1 registered method is a stub whose logic runs as a
  local helper)

## Ported
- `account_move_3.rs` (entry): the pure `_inherit = 'account.move'` extension
  (`ModelMeta::extending`), the registration of all 86 methods of the range in Python file
  order with their decorator metadata (`@api.depends` / `@api.depends_context` /
  `@api.constrains` / `@api.onchange`), `defs()`.
- `account_move_3/helpers.rs`: the dynamic-call shapes (`ids_value` / `ids_of_value` /
  `recs_of_value` / `call_value` / `call_recs`), the `is_invoice` / `is_sale_document` /
  `is_purchase_document` / `is_inbound` / `is_refund` dispatch helpers,
  `origin_db_id` (`move._origin.id`), the `BYPASS_LOCK_CHECK` transcription,
  `get_lang` / `currency_info_of` / `format_lang_env` (`tools.misc.formatLang`) /
  `format_date_env` (`tools.misc.format_date`), the consecutive `groupby_field`
  (`itertools.groupby`).
- `account_move_3/payments_widget.rs`: `_prepare_payments_widget_reconciled_info`,
  `_compute_payments_widget_reconciled_info` (Python L1583-1676).
- `account_move_3/taxes.rs`: `_get_product_base_line_currency_rate`,
  `_prepare_product_base_line_for_taxes_computation`,
  `_prepare_epd_base_line_for_taxes_computation`,
  `_prepare_epd_base_lines_for_taxes_computation_from_base_lines`,
  `_prepare_cash_rounding_base_line_for_taxes_computation`,
  `_prepare_tax_line_for_taxes_computation`,
  `_prepare_non_deductible_base_line_for_taxes_computation`,
  `_prepare_non_deductible_base_lines_for_taxes_computation_from_base_lines`,
  `_get_rounded_base_and_tax_lines` (with the `(sequence, record._origin.id)` sort),
  `_compute_tax_totals`, `_compute_payment_term_details`,
  `_compute_show_payment_term_details` (Python L1678-1996).
- `account_move_3/compute_display.rs`: `_need_cancel_request`, `_compute_need_cancel_request`,
  `_compute_show_invoice_vendor_bill`, `_compute_invoice_partner_display_info`,
  `_compute_invoice_filter_type_domain`, `_compute_bank_partner_id`,
  `_compute_tax_lock_date_message`, `_compute_display_inactive_currency_warning`,
  `_compute_tax_country_id` (with the consecutive `groupby` of Python),
  `_compute_tax_country_code`, `_compute_has_reconciled_entries`,
  `_compute_show_reset_to_draft_button`, `_compute_access_url` (super call),
  `_compute_narration`, `_inverse_narration`,
  `_get_partner_credit_warning_exclude_amount`, `_compute_partner_credit_warning`,
  `_build_credit_warning_message`, `_compute_quick_edit_mode`,
  `_compute_quick_encoding_vals` (Python L1998-2192).
- `account_move_3/duplicates.rs`: `_compute_duplicated_ref_ids`, `_duplicated_ref_ids_depends`,
  `_fetch_duplicate_reference` (the `VALUES`-table SQL, the `UNION ALL` branches, the
  `_filtered_access` filtering), `_get_duplicate_ref_sql_conditions` (as the local
  `duplicate_ref_sql_conditions` helper — see Not ported),
  `_compute_duplicate_move_status` (Python L2194-2344).
- `account_move_3/compute_misc.rs`: `_compute_display_qr_code`, `_compute_display_link_qr_code`,
  `_compute_amount_total_words`, `_compute_incoterm`, `_compute_linked_attachment_id`,
  `_compute_incoterm_location`, `_compute_invoice_incoterm_placeholder`,
  `_compute_abnormal_warnings` (the LAG/STDDEV SQL through `execute_named`),
  `_compute_alerts`, `_compute_taxes_legal_notes`, `_compute_next_payment_date`,
  `_compute_display_send_button`, `_compute_highlight_send_button`,
  `_compute_reconciled_payment_ids`, `_search_next_payment_date`, `_compute_no_followup`,
  `_inverse_no_followup`, `_compute_document_tax_mode`, `_compute_invoice_cash_rounding_id`,
  `_get_alerts`, `_search_reconciled_payment_ids` (Python L2346-2712).
- `account_move_3/inverses.rs`: `_inverse_delivery_date`, `_inverse_tax_totals` (todo),
  `_inverse_amount_total`, `_inverse_partner_id`, `_inverse_company_id` (validation + todo),
  `_inverse_currency_id`, `_inverse_journal_id`, `_inverse_payment_reference`,
  `_inverse_invoice_payment_term_id`, `_inverse_name` (Python L2718-2825).
- `account_move_3/onchanges.rs`: `_onchange_date`, `_onchange_invoice_vendor_bill`,
  `_onchange_fpos_id_show_update_fpos`, `_onchange_partner_id`, `_onchange_name_warning`
  (the sequence-format warning, `%(key)s` interpolation included), `_onchange_journal_id`,
  `_onchange_document_tax_mode`, `_onchange_ineffective_cash_rounding` (Python L2831-2962).
- `account_move_3/checks.rs`: `_check_balanced` (todo, see below), `_get_unbalanced_moves`,
  `_check_fiscal_lock_dates`, `_require_bill_date_for_autopost`, `_check_journal_move_type`,
  `_validate_taxes_country`, `_check_invoice_currency_rate`, `_check_statement_journal`
  (Python L2968-3076).
- `account_move_3/tests.rs` + inline tests: registration order (86 methods), decorator flags,
  the `duplicate_move_types` table, the ids/`__new_id__` round trips, the `BYPASS_LOCK_CHECK`
  marker. 10 tests, all passing.

## Not ported (todo!() in code)
- `_inverse_tax_totals` — uses `_disable_recursion` (account_move.py:8007, unit
  account-mdl-account_move_7) and `_sync_dynamic_line` (account_move.py:3694, unit
  account-mdl-account_move_4), two `@contextmanager` whose guarded body cannot cross the
  dynamic-call boundary (account_move.py:2722). The body's logic (tax-group adjustments from
  `tax_totals['subtotals']` + final `self._compute_amount()`) is described in the todo text.
- `_inverse_company_id` — the ValidationError part is ported; `_conditional_add_to_compute`
  (account_move.py:2787, unit account-mdl-account_move_7) takes a Python predicate that
  cannot cross the dynamic-call boundary.
- `_inverse_currency_id` — same (`account_move.py:2793`).
- `_inverse_journal_id` — same (`account_move.py:2800`).
- `_inverse_payment_reference` — same (`account_move.py:2811`).
- `_inverse_invoice_payment_term_id` — same (`account_move.py:2817`).
- `_inverse_name` — same (`account_move.py:2822`), followed by
  `self._update_sequence_made_gap()` (account_move.py:2825, unit
  account-mdl-account_move_6).
- `_check_balanced` — `@contextmanager` (account_move.py:2969); the guarded body and the
  `_disable_recursion` guard (account_move.py:2973) cannot cross the dynamic-call boundary.
  The balance check itself is `_get_unbalanced_moves` (fully ported); create/write (unit
  account-mdl-account_move_2) reassemble the wrapper.
- `_get_duplicate_ref_sql_conditions` — the registered method is a stub (the SQL-fragment
  argument cannot cross the dynamic-call boundary), but the logic IS ported: the local
  `duplicate_ref_sql_conditions` helper runs inside `_fetch_duplicate_reference` exactly as
  the Python method body does.

## Dropped (no Rust equivalent needed)
- `del context` (account_move.py:2099) — Python local-variable cleanup, no semantic effect.

## Deviations from the Python behaviour
- Recordset arguments travel through dynamic calls as ids (contract §14): a stored id as
  `Int`, a record under construction as the `__new_id__` object (`NewId::to_value`, so the
  lines of an unsaved move keep working), an empty recordset as `False`. Consequences:
  - the `aml` / `currency` keys of the `_get_all_reconciled_invoice_partials` dicts are read
    as record IDS (its port, unit account-mdl-account_move_6, must return ids);
  - `_fetch_duplicate_reference` returns `{stringified origin move id: duplicate ids}`
    instead of a dict keyed by recordsets;
  - `_build_credit_warning_message`'s `record` argument is browsed on the caller's model
    (every in-tree caller passes an `account.move`);
  - `_get_unbalanced_moves`'s `container['records']` is browsed on the caller's model.
- `@api.depends(lambda self: self._duplicated_ref_ids_depends())` is flattened to its
  constant result on the registration (the callable itself is also ported as a method).
- `_get_duplicate_ref_sql_conditions` is invoked directly (SQL argument), not through the
  registry — extensions cannot override it through the ORM.
- `RedirectWarning` of `_onchange_partner_id` is raised as `OdooError::user`: the port's
  error type has no redirect variant, so the action id / button text are dropped.
- `tools.get_lang` is reduced to context lang → `en_US` → built-in `en_US` data (no
  `res.lang` fallback chain), like the base `res.lang` port; `formatLang` / `format_date`
  resolve their `LangInfo` through it.
- `_()` / `self.env._(...)` keep the English source text (translations are data in the
  port); the `%(key)s` interpolations are built with `format!`.
- `fields.Date.add(date, days=n)` maps to a chrono day addition (a relativedelta with only
  `days` is a plain day shift); the sort keys raise an internal error when
  `record._origin.id` is `None` (Python raises `TypeError` comparing `None`).
- `sale=journal and journal.type == 'sale'` sends a plain `False` where Python sends the
  falsy empty recordset (truthiness-equivalent for `_get_lock_date_violations`).
- Missing keys of the `partial_info` / `tax_totals` dict reads raise internal errors carrying
  the Python `KeyError` message.

## Dependencies added
- None (odoo, odoo-orm, odoo-tools, chrono, serde_json, regex already in the crate).

## For the integrator
- Point `account_move_3::helpers::BYPASS_LOCK_CHECK` back to `account_move::BYPASS_LOCK_CHECK`
  (unit account-mdl-account_move) — local transcription, same as `account_move_2`.
- Replace the nine `todo!()` call sites listed above once units account-mdl-account_move_4 /
  _6 / _7 land: `_disable_recursion`, `_sync_dynamic_line`, `_conditional_add_to_compute`
  (predicate arguments — the predicates are written out verbatim in each todo text),
  `_update_sequence_made_gap`; reassemble `_check_balanced` from the stub comment plus
  `_get_unbalanced_moves`.
- Cross-unit contracts this unit relies on:
  - `_get_all_reconciled_invoice_partials` (unit account-mdl-account_move_6) must return
    dicts whose `aml` and `currency` keys carry record ids (not recordsets);
  - `_sync_dynamic_line_needed_values` (unit account-mdl-account_move_4) must return a list
    of `[grouping_key, values]` pairs (the `needed_terms = list(dict.items())` shape);
  - `_fetch_duplicate_reference` returns `{stringified origin move id: duplicate ids}` —
    `_compute_duplicated_ref_ids` (this unit) is its only in-file consumer.
- The registered `_get_duplicate_ref_sql_conditions` stub should keep its name for
  `_inherit` parity; its callers keep using the local helper.
## Integration pass (account-integration, 2026-12-23)
- `_check_balanced` gained the closure-taking `check_balanced_impl` (checks.rs):
  it runs the body inside `disable_recursion('check_move_validity')` and raises
  on `_get_unbalanced_moves` unless disabled; `_get_unbalanced_moves` shares the
  `get_unbalanced_moves_of` query with it.
- The registered `_check_balanced` body stays a `todo!` (contract Â§13); the
  in-crate callers (units _4/_6, account_move_line_2/_3) use the impl.
- `_disable_recursion` / `_sync_dynamic_line` / the six
  `_conditional_add_to_compute` seams of `inverses.rs` are wired: the impls of
  units account-mdl-account_move_7 (`tooling::disable_recursion`,
  `tooling::conditional_add_to_compute`) and account-mdl-account_move_4
  (`sync_dynamic_line::dynamic_line_impl`) are called directly, with the Python
  predicates written out as Rust closures.
- `helpers::BYPASS_LOCK_CHECK` is a re-export of `account_move::BYPASS_LOCK_CHECK`.
- `_inverse_name` still calls `_update_sequence_made_gap` dynamically (unit _6).
