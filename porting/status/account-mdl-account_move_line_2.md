# account-mdl-account_move_line_2
- Crate: odoo-addon-account (`crates/addons/account`)
- Source: addons/account/models/account_move_line.py L1464-2917 (a pure
  `_inherit = 'account.move.line'` continuation: only methods, no field
  declaration in the range)
- Status: complete (two honest `todo!()` sites: the epd distribution and the
  three guarded bodies whose two cross-unit context managers cannot travel
  through a dynamic call)

## Ported
- `models/account_move_line_2.rs`: the `AccountMoveLine2` `ModelDef`
  (`ModelMeta::extending(&["account.move.line"])`, no fields) registering all
  64 methods of the range in Python order with their decorators
  (`@api.depends`/`onchange`/`constrains`/`model`/`model_create_multi`/
  `ondelete(false)`/`search`), plus the module split and `defs()`.
- `models/account_move_line_2/helpers.rs`: the dynamic-call shapes
  (`ret_value`/`ret_records`/`call_value`/`call_recs`/`ids_value`/
  `ids_of_value`/`recs_of_value`/`ids_list_value_of`/`origin_db_id`/
  `origin_or_self_id`), the `_ignore_tax_lock_date` sentinel
  (`IGNORE_TAX_LOCK_DATE()`), the currency/record shorthands (`currency_round`,
  `currency_is_zero`, `currency_compare_amounts`, `currency_get_conversion_rate`),
  `float_compare`, `py_isdecimal`, `to_date` and the frozendict-keyed map
  helpers (`frozen_get`/`frozen_contains`/`frozen_slot`); tests.
- `computes.rs`: `_compute_epd_needed` (defaults + candidate filter; the
  distribution behind a `todo!()`, see Not ported), `_compute_is_refund`,
  `_compute_term_key`, `_compute_analytic_distribution`,
  `_get_analytic_distribution_arguments`, `_compute_payment_date`,
  `_compute_exchange_move`, `_compute_sql_payment_date` (the `compute_sql`
  token convention: `TableSQL::from_token` + `get_field_sql`, answering the
  `[sql, params]` pair), `_compute_reconciled_lines_ids`,
  `_compute_reconciled_lines_excluding_exchange_diff_ids`,
  `_compute_parent_id`, `_compute_no_followup`, `_inverse_no_followup`,
  `_search_payment_date`; tests for the payment-date search domains and the
  recon-limit matching.
- `actions.rs`: `action_payment_items_register_payment`,
  `action_register_payment`.
- `inverses.rs`: `_inverse_partner_id`, `_inverse_product_id`,
  `_inverse_amount_currency`, `_inverse_debit`, `_inverse_credit`,
  `_inverse_analytic_distribution`, `_inverse_account_id`,
  `_inverse_reconciled_lines_ids` (with the inlined
  `_conditional_add_to_compute`, see Deviations).
- `checks.rs`: `_check_constrains_account_id_journal_id`, `_check_off_balance`,
  `_check_payable_receivable`, `_affect_tax_report`, `_check_tax_lock_date`,
  `_check_reconciliation`, `_check_caba_non_caba_shared_tags`,
  `_constrains_matching_number`, `_constrains_deductible_percentage`.
- `crud_read.rs`: `_get_default_read_fields`, `read`, `search_read`,
  `invalidate_model`, `invalidate_recordset`, `_search` (the override passes
  the base `Query::to_token` through to `Records::search_query`),
  `search_fetch` (the `domain_cumulated_balance`/`order_cumulated_balance` and
  `recon_limit` contextualization, `to_tuple`), `_get_recon_limit_from_domain`,
  `_parse_flush_fnames`, `flush_recordset`, `flush_model`,
  `_valid_field_parameter`; tests.
- `crud_write.rs`: `default_get`, `_sanitize_vals`, `_prepare_create_values`,
  `_sync_invoice` (the `@contextmanager` split into `sync_invoice_before` /
  `sync_invoice_after` around the guarded body), `create`, `write` (the full
  prologue: archived account, hashed moves, per-line change detection, the
  reconciliation break, the statement-line undo, the lock-date checks; the
  guarded body ported beneath the `todo!()` with the `env.protecting` guard,
  the tracking log, `super().write`, `_synchronize_business_models`,
  `_check_constrains_account_id_journal_id`, `_check_tax_lock_date` and the
  analytic unlink); tests.
- `unlink.rs`: `_unlink_except_posted`, `_prevent_automatic_line_deletion`,
  `_except_hashed_entry_lines`, `unlink` (prologue ported; the guarded
  `super().unlink()` behind the `todo!()`).
- `misc.rs`: `_format_aml_name`, `_compute_display_name`,
  `_compute_has_invalid_analytics`, `copy_data`, `_search_panel_domain_image`
  (the typed `Query` plumbing), `is_payment`,
  `_get_reconciliation_aml_field_value`; tests.
- `reconcile.rs`: `_prepare_move_line_residual_amounts`,
  `_prepare_reconciliation_single_partial` (the full currency-selection,
  partial-amount, rounding-range-overlap and exchange-difference computation).

## Not ported (todo!() in code)
- `_compute_epd_needed` — the distribution part (account_move_line.py:1477
  `grouping_function`, :1484 `dispatch_exclude_function`): Python passes those
  callables to `account.tax._dispatch_taxes_into_new_base_lines` /
  `_aggregate_base_lines_tax_details` (units account-mdl-account_tax*); a
  function argument cannot travel through a dynamic call. The compute still
  sets `epd_dirty`/`epd_needed` defaults and filters the candidate lines.
- `create` (account_move_line.py:2188), `write` (:2313), `unlink` (:2419) —
  the bodies are wrapped in the `@contextmanager`s
  `account.move._check_balanced` (account_move.py:2969, unit
  account-mdl-account_move_3) and `account.move._sync_dynamic_lines`
  (account_move.py:3870, unit account-mdl-account_move_4); a `yield` cannot
  cross a dynamic call. Everything around them (prologues, the
  `env.protecting` guards, the `_sync_invoice` enter/exit phases and the
  post-`with` logic) is ported right next to the `todo!()`.

## Dropped (no Rust equivalent needed)
- `from odoo.addons.web.controllers.utils import clean_action` — module-level
  import of the file header, unused in this range (belongs to the defining
  unit's header).
- The Python `ExitStack` of `create` — expressed by nesting the second
  `env.protecting` guard around the expressible context-manager exit phases
  (see Deviations).

## Deviations from the Python behaviour
- `_ignore_tax_lock_date = object()` → the marker value
  `helpers::IGNORE_TAX_LOCK_DATE()`, compared with Python equality
  (`context.get(...) is not sentinel` → `!=`), the convention of the committed
  `account_move.rs` sentinels.
- `_conditional_add_to_compute` (account_move_line.py:4180, unit
  account-mdl-account_move_line_3) is inlined at its three call sites (its
  `condition` argument is a lambda, which cannot travel through a dynamic
  call); the inlined form skips any later override of that method in the MRO.
- `account.move._get_protected_vals(vals, records)` (account_move.py:4008,
  unit account-mdl-account_move_4) is inlined as `protected_vals()` for the
  same reason (it returns `(fields, records)` pairs); same computation
  (`inverse or writable compute` → `pool.field_computed`, `tax_totals` skip).
- `_sync_invoice` (`@contextmanager`) becomes the enter/exit pair
  `sync_invoice_before`/`sync_invoice_after` around the guarded body; in
  `create` the ExitStack `env.protecting` guard covers the ported
  `_sync_invoice` exit phase (in Python it also covers the two cross-unit
  exits, which the integrator wraps); in `write` the container stays the
  original `self` while the body works on `line_to_write`, as in Python.
- `_get_recon_limit_from_domain` walks the legacy leaves of the optimized
  domain (`Domain::iter_legacy`, 3-element conditions) instead of
  `iter_conditions()`: the `DomainCondition` internals are `pub(crate)` (unit
  orm-domain). Same leaf set and order; negated leaves are matched too, as in
  Python.
- `_search_payment_date` returns an internal error for negative operators
  (Python returns `NotImplemented`, which the field machinery rejects the same
  way); the `in` operator recurses through the method chain and answers
  `Domain.OR(...)` in its legacy list form.
- `_search` / `search_fetch` overrides call the base through the chain with a
  *different self* (`cx.call_super(&contextualized, ...)`, the Python
  `super(AccountMoveLine, contextualized).…` idiom); the base `_search`
  answers the `Query::to_token` read back by `Records::search_query`.
- `invalidate_model`/`invalidate_recordset` implement
  `field._get_cache(self.env)` with `Cache::get_records` (all cached amls) and
  `Cache::get_values` (the amls of `self`), then invalidate the related moves
  through their `invalidate_recordset` chain entry.
- `_valid_field_parameter` takes the field *name* (a `Field` object cannot
  travel through `call`); the base check is
  `odoo_orm::models::valid_field_parameter`.
- `_compute_sql_payment_date` follows the port's `compute_sql` convention: the
  `table` argument is a token (`TableSQL::from_token`), the answer is the
  `[sql, params]` pair.
- Dynamic-call argument shapes (recordsets cannot travel through `call`,
  contract §14): `_get_analytic_distribution_arguments(root_plans)` takes the
  root-plan ids; `is_payment(aml)` takes the aml ids and answers a recordset;
  `_inverse_reconciled_lines_ids` passes the `_reconcile_plan` groups as a
  list of id-lists; `_field_will_change(line, vals, field_name)` takes the
  line ids; `_track_record` takes the line id and answers/accepts the
  tracked-field names, with `initial_values`/`end_values` keyed by the record
  id (as strings, the JSON convention); `create` passes `tracked_fnames`
  positionally, `unlink` as the `track_fnames` keyword, as in Python.
- Reconciliation shapes: `aml_values['aml']`, `res['debit_aml']`/
  `res['credit_aml']` carry record ids; `shadowed_aml_values` and the returned
  `available_residual_per_currency` map are keyed by the record id
  (`"False"` for an empty currency) instead of the recordsets; the mutated
  `debit_values`/`credit_values` travel back through `res['debit_values']`/
  `res['credit_values']` (Python mutates the caller's dicts in place).
- `_get_reconciliation_aml_field_value` reads `shadowed_aml_values` keyed by
  the record id.
- `copy_data` reads the extended vals dict back from
  `_copy_data_extend_business_fields` (Python mutates it in place; the callee
  must return it).
- `_search_panel_domain_image` keys the returned image by the root id string
  (Python keys it by the int id) and reads the codes through the typed `Query`
  plumbing.
- `empty_line[fname]` (the tracking logs) reads the field through the empty
  recordset (`field_get` on a null record), which answers the falsy value of
  the field as Python does.
- `_constrains_matching_number`'s `matching_number.isdecimal()` is checked with
  ASCII digits (`py_isdecimal`); Python's `str.isdecimal()` accepts Unicode
  decimal digits, which matching numbers never use in practice.
- `join_mapped_names`/`comma_mapped_names` render `%(fields)s`/`%(entries)s`
  of the hashed-moves `UserError`; the field-name list renders as the port's
  `Value` list string (Python renders `str(list)`).

## Dependencies added
- (none — everything used is already in the crate/unit manifest: odoo,
  odoo-tools, odoo-orm, chrono, regex)

## For the integrator
- Wire `.compute_sql("_compute_sql_payment_date")` onto the `payment_date`
  FieldDef (account_move_line/model.rs:611-616, unit
  account-mdl-account_move_line); the method itself is registered here and
  follows the token convention.
- Wrap the `create`/`write`/`unlink` bodies in
  `account.move._check_balanced` (unit account-mdl-account_move_3) and
  `account.move._sync_dynamic_lines` (unit account-mdl-account_move_4) once
  that unit exposes its closure-taking context-manager forms, and run their
  exit phases right after the `_sync_invoice` exit (inside the ExitStack
  guard of `create`), exactly as the Python `with` statements do; the guarded
  bodies are in place right below each `todo!()`.
- `_compute_epd_needed`: restore the distribution once the account.tax units
  provide a callable-carrying shape for `_dispatch_taxes_into_new_base_lines`
  and `_aggregate_base_lines_tax_details` (the `frozendict`-keyed maps of the
  Python code are `frozen_get`/`frozen_slot` here); the grouping keys carry
  `move_id` (the origin id), `account_id`, `analytic_distribution`, `tax_ids`
  (`[Command.set(ids)]`) and `display_type: 'epd'`.
- Cross-unit methods invoked dynamically, whose registered forms must match
  the shapes used here: `_related_analytic_distribution`,
  `_validate_distribution`, `_create_analytic_lines`, `_reconcile_plan`,
  `_reconciled_by_number` (matching number → ids map), `_get_reconciliation_
  aml_field_value` (shadowed values keyed by record id),
  `_prepare_exchange_difference_move_vals` (unit
  account-mdl-account_move_line_3); `_merge_distribution`
  (analytic_mixin.py:292, the analytic addon) must answer the merged dict as a
  `Ret::Value`; `res.company._get_lock_date_violations`/`_format_lock_dates`
  (the account `company.py` unit); `_get_lock_date_protected_fields`
  (`{'fiscal': [...], 'tax': [...], 'reconciliation': [...]}` of field names);
  `_get_integrity_hash_fields`; `account.move._field_will_change(line_ids,
  vals, field_name)` (account_move.py:7971, unit account-mdl-account_move_7);
  `_track_disabled`/`_track_get_fields`/`_track_record`/`_track_finalize`/
  `_get_html_link` (the mail.track.mixin unit); `_synchronize_business_models`
  and `_check_fiscal_lock_dates` (the account.move units);
  `account.bank.statement.line.action_undo_reconciliation`;
  `account.analytic.account`/`account.analytic.distribution.model` (the
  analytic addon); `account.root._from_account_code` (the base account.unit);
  `account.move.invalidate_recordset` (the chain entry of the moves).
- `_get_default_read_fields` answers every field but the five Json key fields
  (`term_key`, `epd_key`, `epd_needed`, `discount_allocation_key`,
  `discount_allocation_needed`); `read`/`search_read` default to it when the
  caller passes no fields.
## Integration pass (account-integration, 2026-12-23)
- `create`/`write`/`unlink` wrap their bodies in the moves' context managers
  through the in-crate closure-taking forms: `check_balanced_impl` around
  `sync_dynamic_lines_impl` around the ported bodies (the Python `with`
  nesting; the create keeps the ExitStack `protecting` window around the
  `_sync_invoice` exit).
- `_sync_invoice` is exposed as `crud_write::sync_invoice_impl` (closure form,
  reading `container['records']` at enter and exit) for the move-side sync
  stack; the registered form stays absent (contract Â§13).
- The three inlined `_conditional_add_to_compute` copies of `inverses.rs` now
  dispatch to `account_move_line_3::actions::conditional_add_to_compute_impl`
  (the MRO override behaviour is restored).
- `payment_date` carries its `compute_sql` (wired here earlier by the lead).
