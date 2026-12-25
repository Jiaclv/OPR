# account-mdl-company_2
- Crate: `crates/addons/account` (`odoo_addon_account`)
- Source: `addons/account/models/company.py` L73-1541 (`ResCompany`, the accounting fields + the methods whose `def` is in the range)
- Status: complete (with the `todo!()` list below)

## Ported
- `company_2.rs` (entry): the local transcription of the module constants the
  range uses (`MONTH_SELECTION`, `STORNO_*`, `INTEGRITY_HASH_BATCH_SIZE`,
  `SOFT_LOCK_DATE_FIELDS`, `LOCK_DATE_FIELDS`, `MAX_HASH_VERSION`,
  `ACCOUNT_DOMAIN`), the `company_default_for` helper (data table
  `COMPANY_DEFAULT_FOR` + the compute/inverse/compute_sql closure builders),
  the pure-extension `ModelDef` (`ModelMeta::extending(&["res.company"])`) with
  all 88 fields (L77-392) and all 70 methods (L394-1541) in Python order,
  `defs()`, and 15 tests (meta/fields/methods/decorators/contract tables +
  `get_new_account_code`, `_check_fiscalyear_last_day`,
  `compute_fiscalyear_dates`, `_get_unreconciled_statement_lines_domain`,
  `_get_batch_payment_sequence_values` on a `null_cursor` fixture).
- `company_2/util.rs`: the dynamic-call plumbing (`ids_of_value`,
  `rec_ids_value`, `id_or_false`, `ret_value/records/object`, `call_object`),
  `date_min`, `month_days` (`calendar.monthrange[1]`), `get_lang` /
  `format_date_value` (`tools.misc.format_date`), and the `_ref_vat` table of
  `base/models/res_partner.py:62` (imported at company.py:15).
- `company_2/computes.rs`: the 20 compute/inverse methods (L433-607,
  1282-1290) — domestic fiscal position, fiscal-country group codes, multivat
  foreign countries, fiscal country, enabled tax countries, vat_disabled (+inverse),
  invoice terms html, the four soft user lock dates (+ depends_context), the
  hard one, storno, qr_code (pass), has_ledger, `_get_default_vat_disabled_tax`,
  company vat placeholder — plus the three `company_default_for` hook bodies.
- `company_2/checks.rs`: `_check_audit_trail_restriction`,
  `_check_fiscalyear_last_day`, `_check_default_taxes_type`.
- `company_2/lock_dates.rs`: `_get_unreconciled_statement_lines_redirect_action`,
  `_get_unreconciled_statement_lines_domain`, `_validate_locks` (incl. the two
  `RedirectWarning`s), `_get_user_lock_date`, `_get_user_fiscal_lock_date`,
  `_get_violated_soft_lock_date`, `_get_lock_date_violations`,
  `_format_lock_dates`, `_get_violated_lock_dates`.
- `company_2/batch_payment.rs`: `get_next_batch_payment_communication`,
  `_get_company_root_delegated_field_names` (super + the four names),
  `_initiate_account_onboardings`, `_get_batch_payment_sequence_values`,
  `_create_batch_payment_sequence`.
- `company_2/crud.rs`: `create` (@api.model_create_multi: chart-template
  precommit hook via `cr.precommit.add` + batch sequence) and `write`
  (`_validate_locks`, user-field invalidation, the `cr.cache` pops, the
  account-code reflection, the currency guard, the lock-exception recreation).
- `company_2/accounts.rs`: `get_new_account_code` (+ pure impl),
  `reflect_code_prefix_change`, `get_chart_of_accounts_or_fail` (RedirectWarning),
  `install_l10n_modules` (precommit try_loading), `_existing_accounting`,
  `_chart_template_selection`, `_get_default_opening_move_values`,
  `opening_move_posted`, `get_unaffected_earnings_account` (search + code
  decrement + `_load_records`), `_update_opening_move` (the port of the two
  generators as `OpeningMoveContext::del_lines` / `update_vals`, taking the
  `{account_id: [debit, credit]}` object shape).
- `company_2/actions.rs`: `setting_init_bank_account_action`,
  `setting_init_credit_card_account_action`, `action_save_onboarding_sale_tax`,
  `action_save_onboarding_company_data`, `_action_check_hash_integrity`.
- `company_2/hash_integrity.rs`: `_check_hash_integrity` (DECLARE/FETCH/CLOSE
  cursor loop, per-prefix hash verification against `MAX_HASH_VERSION`),
  `_with_locked_records` (signature; body todo), `compute_fiscalyear_dates`.
- `company_2/stock.rs`: `action_close_stock_valuation`, `_get_accrual_candidate_lines`,
  `_get_accrual_data`, `get_inventory_value` (+impl), `get_inventory_accounting_value` (+impl),
  `_action_close_stock_valuation`, `_cron_post_stock_valuation` (relativedelta day=31
  month-end check), `_get_inventory_valuation_products_domain`,
  `_get_inventory_valuation_products`, `_get_accounts_by_product`,
  `_get_extra_balance`, `_get_stock_valuation_account_vals`.

## Not ported (todo!() in code)
- `compute_from_ir_default` / `inverse_to_ir_default` / `compute_sql_ir_default`
  (the `company_default_for` closures of `base/models/res_company.py:21/30/36`,
  wired into the 11 company-dependent fields of the class) — need
  `Field.get_company_dependent_fallback` (unit orm-fields-2) and `ir.default.set`
  (unit base-ir-model-data).
- `_with_locked_records` (company.py:1255-1269) — `records` is a recordset of
  an arbitrary model; the dynamic-call convention carries ids only, so the
  model to `lock_for_update` is unknown (needs a `(model, ids)` encoding once a
  caller is ported).
- `_format_lock_dates` reaches `odoo_tools::i18n::format_list`, which is itself
  a `todo!()` (CLDR list patterns); everything before that call (the
  `fields_get` string lookup, the sort, the per-entry formatting) is ported.

## Dropped (no Rust equivalent needed)
- The `PEPPOL_*` constants of company.py (lines 37-53) are not transcribed —
  no method of this range uses them (they belong to unit account-mdl-company).
- The `_lt(...)` lazy-translation wrappers of `_ref_vat` are written as their
  English source text.
- `tracking=True` on the lock-date fields is registered via `FieldDef::tracking(true)`
  (the mail.thread tracking *machinery* behind the flag is the mail addon's).

## Deviations from the Python behaviour
- The Python class is `_name = _inherit = ['res.company', 'mail.thread']`; per
  the unit-split convention this unit registers a pure extension of
  `res.company` only (`ModelMeta::extending(&["res.company"])`). The
  mail.thread part of the MRO must be provided by the integrator.
- The dicts Python keys by recordsets travel as objects keyed by record id
  (contract §13): `get_inventory_value` / `get_inventory_accounting_value`
  (account id → float), `_get_accounts_by_product` (product id → valuation /
  variation / expense), `_get_extra_balance`, the `inventory_data` context
  key, and the `move` entry of `_get_accrual_data` (ids, `false` when empty).
- `_update_opening_move` takes the `{account_id: [debit, credit]}` object the
  account_account unit's `_load_precommit_update_opening_move` builds; a
  `null` (or `false`) debit/credit stands for Python's `None`.
- `install_l10n_modules` returns the super result as a `Value` (a recordset
  result reads as its ids); Python returns it untouched.
- `_check_hash_integrity` keeps record ids in `prefix2result` (Python keeps
  recordsets) and re-reads their fields through browse; the per-prefix results
  are collected in `HashMap` order, not Python's insertion order (the `results`
  list content is identical).
- `_compute_user_hard_lock_date` raises an internal error on a company without
  parents (Python's `max()` of an empty generator, a `ValueError`).
- `fields.Date.to_date(False)` in `_validate_locks`'s dict comprehension keeps
  no entry (Python maps falsy values to `False`, which the `.get()` consumers
  read as absent — same behaviour).
- The `UserError` message of `_update_opening_move` normalises the Python
  line-continuation whitespace to single spaces.

## Dependencies added
- none (only `chrono`, `odoo-tools`, `odoo-orm` — already in the crate).

## For the integrator
- Constants transcribed locally (dedupe at integration): `MONTH_SELECTION`,
  `STORNO_MANDATORY_COUNTRIES`, `STORNO_OPTIONAL_COUNTRIES`,
  `INTEGRITY_HASH_BATCH_SIZE`, `SOFT_LOCK_DATE_FIELDS`, `LOCK_DATE_FIELDS`
  (home: unit account-mdl-company, company.py L1-70), `MAX_HASH_VERSION`
  (account_move.py:49, home: the account_move unit), `ACCOUNT_DOMAIN`
  (product.py:10, home: the product unit), `_ref_vat`
  (base/models/res_partner.py:62, home: unit base-res-partner).
- Cross-unit dynamic calls this unit makes at runtime (no import needed, but
  the callee must exist in the composed registry): `account.chart.template`
  (`_get_chart_template_data`, `ref`, `_guess_chart_template`,
  `_select_chart_template`, `try_loading`, `_load`),
  `onboarding.onboarding(.step)` (`_search_or_create_progress`,
  `action_validate_step`), `ir.sequence` (create, `next_by_id`), `ir.qweb._render`,
  `account.journal.group.search_count`, `account.lock_exception`
  (`_get_active_exceptions_domain`, `_recreate`),
  `account.accrued.orders.wizard` (`new`, `_compute_move_vals`,
  `_get_accrual_pending_cogs_vals`, `create_entries`),
  `product.product._get_product_accounts`, `uom.uom._compute_quantity`,
  `res.company` (`_get_company_today`, `_get_company_tz` — base-res-company),
  `res.company` L1543-1646 methods (`_get_last_closing_move`,
  `_get_closing_move_extra_vals`, `_get_closing_move_extra_aml_vals`,
  `_get_continental_realtime_variation_vals`, `_prepare_inventory_aml_vals` —
  unit account-mdl-company_3), `account.move` (`_search` query token,
  `_calculate_hashes`, `_post`, `_get_records_action`),
  `account.account` (`_check_company_domain`, `_load_records`),
  `account.tax` / `account.fiscal.position` / `account.journal`
  (`_check_company_domain`), `res.lang._get_data`, `res.users.has_group`.
- The 11 `company_default_for` fields of the class
  (`COMPANY_DEFAULT_FOR`) carry the todo-ing compute/inverse/compute_sql
  closures and `compute_sudo=true`. (The `write_sequence=-10` note that stood
  here was wrong: neither `base/models/res_company.py:19` nor the account
  fields declare such a parameter — checked by the lead on 2026-12-22.)
- `_with_locked_records` needs a `(model, ids)` encoding for its `records`
  argument (or a generic-recordset `Value`) before any caller can use it.
- The tests build a stub `res.company` fixture (`Registry::init` +
  `Environment::null_cursor`) with only the fields the exercised methods read;
  the real base fields (`country_code`, `currency_id`, `parent_ids`, ...) come
  from the base-res-company unit at integration time.
## Integration pass (account-integration, 2026-12-23)
- The transcribed constants are re-exports now: `MONTH_SELECTION`,
  `STORNO_*`, `INTEGRITY_HASH_BATCH_SIZE`, `SOFT_LOCK_DATE_FIELDS`,
  `LOCK_DATE_FIELDS` from `company.rs`; `MAX_HASH_VERSION` from
  `account_move.rs`; `ACCOUNT_DOMAIN` from `product.rs`. `_ref_vat` stays local
  until the base-res-partner unit lands it.
- `_compute_from_ir_default` / `_inverse_to_ir_default` are implemented (the
  ORM's `get_company_dependent_fallback` and `ir.default.set` are reachable);
  `_compute_sql_ir_default` keeps its `todo!` (it needs
  `res.company._cached_data`, absent from the base crate).
